//! Distance fields made on a job pool (UI-18): the first frame of a large title makes no field
//! on the painting thread and draws hinted bitmaps; once its fields land the run swaps to them
//! in one frame, the same frame a tree without jobs draws.

use std::path::Path;
use std::sync::Arc;

use euc_kernel::{JobMode, JobSystem};
use euc_ui::{
    Canvas, Color, DrawCmd, ReactiveCx, ScreenLayer, Text, TextSource, UiFrameInput, UiRootDesc,
    UiTree,
};

const W: u32 = 200;
const H: u32 = 60;
const SHEET: &str =
    "Text { font-size: 24; padding: 0; color: #ffffff; text-shadow: 1 2 2 #000000; }";
/// No ligatures: every glyph is one the font's printable ASCII prewarm makes.
const TITLE: &str = "Wave 12 cleared";

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

/// A HUD showing `TITLE` at 24 px, with fields on `jobs` and prewarm as given; not updated.
fn tree(jobs: Option<Arc<JobSystem>>, prewarm: bool) -> UiTree {
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.set_field_prewarm(prewarm);
    ui.set_field_jobs(jobs);
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(SHEET).unwrap();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.insert(hud, Text::new(TextSource::Raw(TITLE.into())))
        .unwrap();
    ui
}

fn update(ui: &mut UiTree) {
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
}

/// (field glyphs, coverage glyphs) drawn, shadows left out.
fn kinds(ui: &UiTree) -> (usize, usize) {
    let cmds = &ui.draw_list().cmds;
    (
        cmds.iter()
            .filter(|c| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur == 0.0))
            .count(),
        cmds.iter()
            .filter(|c| matches!(c, DrawCmd::Glyph { color, .. } if color.r > 0.5))
            .count(),
    )
}

fn image(ui: &UiTree) -> Vec<[u8; 4]> {
    let mut canvas = Canvas::new(W, H, Color::rgba8(40, 60, 90, 255));
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    canvas.pixels
}

/// The glyphs of the title with ink.
const INKED: usize = 13;

#[test]
fn a_frame_that_first_shows_a_title_makes_no_field_on_the_painting_thread() {
    let mut ui = tree(Some(Arc::new(JobSystem::new(2))), false);
    update(&mut ui);
    assert_eq!(
        ui.text().field_stats().inline,
        0,
        "no field made while painting"
    );
    // Every glyph of the run is drawn from a hinted bitmap: fields land only when a frame
    // collects them, so the first frame has none.
    assert_eq!(kinds(&ui), (0, INKED));

    // Fields land; the next frame draws the run from them, as a tree without jobs does.
    ui.wait_fields();
    update(&mut ui);
    assert_eq!(ui.text().field_stats().inline, 0);
    let mut inline = tree(None, false);
    update(&mut inline);
    assert!(inline.text().field_stats().inline > 0);
    assert_eq!(kinds(&ui), kinds(&inline));
    assert_eq!(kinds(&ui), (INKED, 0));
    assert!(
        image(&ui) == image(&inline),
        "the swapped frame equals the inline one"
    );
}

#[test]
fn fields_land_without_waiting_and_the_run_swaps_in_one_frame() {
    let mut ui = tree(Some(Arc::new(JobSystem::new(2))), false);
    update(&mut ui);
    let first = kinds(&ui);
    assert_eq!(first.0, 0);
    // Frames go on; each run is all bitmaps or all fields, and within a few hundred frames the
    // pool has made every field.
    let mut frames = 0;
    loop {
        std::thread::yield_now();
        update(&mut ui);
        let (fields, bitmaps) = kinds(&ui);
        assert!(
            (fields, bitmaps) == (0, INKED) || (fields, bitmaps) == (INKED, 0),
            "a mixed run: {fields} and {bitmaps}"
        );
        if fields > 0 {
            break;
        }
        frames += 1;
        assert!(frames < 100_000, "fields never landed");
    }
    assert_eq!(ui.text().pending_fields(), 0);
}

#[test]
fn a_prewarmed_font_draws_its_title_from_fields_once_loaded() {
    // A deterministic pool: the same run every time.
    let pool = JobSystem::with_mode(
        2,
        JobMode::Deterministic {
            single_thread: false,
        },
    );
    let mut ui = tree(Some(Arc::new(pool)), true);
    // The loading screen waits for the prewarm; the title then needs no new field.
    ui.wait_fields();
    update(&mut ui);
    let stats = ui.text().field_stats();
    assert_eq!((stats.inline, stats.pending), (0, 0));
    assert_eq!(kinds(&ui), (INKED, 0));
}
