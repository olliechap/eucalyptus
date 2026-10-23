//! Golden captures of the sample menu and HUD, drawn on the GPU. On a software driver
//! (lavapipe) each frame is compared with its PNG in `tests/goldens/`; on any adapter it must
//! match the CPU canvas. Each test returns early when there is no adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_UI_BLESS=1 cargo test -p euc_ui --test goldens` and review the PNGs.

use std::path::{Path, PathBuf};

use euc_rhi::{Device, Format, TextureDesc, TextureUsage};
use euc_ui::{
    sample_hud, sample_menu, Canvas, Color, ReactiveCx, UiDriver, UiKey, UiRenderer, UiTree,
    SAMPLE_HEIGHT as H, SAMPLE_WIDTH as W,
};

const BLESS_ENV: &str = "EUC_UI_BLESS";
/// Per-channel levels a pixel may differ by.
const TOLERANCE: u8 = 2;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

fn render(device: &Device, ui: &UiTree) -> Vec<u8> {
    let target = device
        .create_texture(&TextureDesc::d2(
            "test.ui.golden",
            W,
            H,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let mut gpu = UiRenderer::new(device, Format::Rgba8Unorm).unwrap();
    gpu.render(ui, target, Some(Color::BLACK)).unwrap();
    device.read_texture_rgba8(target).unwrap()
}

/// Largest per-channel difference and how many pixels differ by more than [`TOLERANCE`].
fn diff(a: &[u8], b: &[u8]) -> (u8, usize) {
    assert_eq!(a.len(), b.len());
    let mut worst = 0;
    let mut over = 0;
    for (x, y) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let d = (0..4).map(|c| x[c].abs_diff(y[c])).max().unwrap_or(0);
        worst = worst.max(d);
        if d > TOLERANCE {
            over += 1;
        }
    }
    (worst, over)
}

/// Checks a frame against the canvas and, on a software driver, against its golden.
fn check(name: &str, ui: &UiTree) {
    let Ok(device) = Device::headless() else {
        return;
    };
    let gpu = render(&device, ui);
    assert!(device.take_validation_errors().is_empty());

    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let cpu: Vec<u8> = canvas.pixels.iter().flatten().copied().collect();
    let (worst, over) = diff(&gpu, &cpu);
    assert_eq!(over, 0, "{name}: GPU and canvas differ, worst {worst}");

    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = golden_path(name);
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::save_buffer(&path, &gpu, W, H, image::ColorType::Rgba8).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()))
        .to_rgba8();
    assert_eq!(golden.dimensions(), (W, H), "{name}: golden size");
    let (worst, over) = diff(&gpu, golden.as_raw());
    assert_eq!(
        over, 0,
        "{name}: {over} pixels off the golden, worst {worst} levels"
    );
}

#[test]
fn sample_menu_matches_its_golden() {
    let mut driver = UiDriver::new(sample_menu(font(), W, H).unwrap(), ReactiveCx::new());
    // The first step focuses Play; the second moves to Options.
    driver.press(UiKey::Down);
    driver.press(UiKey::Down);
    assert_eq!(driver.text("Button:focus")[0].1, "Options");
    check("sample_menu", &driver.tree);
}

#[test]
fn sample_hud_matches_its_golden() {
    let driver = UiDriver::new(sample_hud(font(), W, H).unwrap(), ReactiveCx::new());
    let (boxes, glyphs, _, _) = driver.tree.draw_list().stats();
    assert!(boxes >= 3 && glyphs >= 5, "{boxes} boxes, {glyphs} glyphs");
    check("sample_hud", &driver.tree);
}
