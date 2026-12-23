//! Golden captures of the sample menu and HUD, drawn on the GPU. On a software driver
//! (lavapipe) each frame is compared with its PNG in `tests/goldens/`; on any adapter it must
//! match the CPU canvas. The HUD is also drawn on a float (HDR) target, where white is scaled
//! to the paper white. Each test returns early when there is no adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_UI_BLESS=1 cargo test -p euc_ui --test goldens` and review the PNGs.

use std::path::{Path, PathBuf};

use euc_rhi::{Device, DeviceType, Format, TextureDesc, TextureUsage};
use euc_ui::{
    add_browser_strings, sample_hud, sample_menu, sample_session_browser, BrowserStyle, Canvas,
    Color, ReactiveCx, SessionBrowserScreen, UiDriver, UiKey, UiRenderer, UiRootDesc, UiTree,
    BROWSER_STYLE, SAMPLE_BROWSER_HEIGHT, SAMPLE_BROWSER_WIDTH, SAMPLE_HEIGHT as H,
    SAMPLE_WIDTH as W,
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

/// The tree's viewport in pixels: the size its frame is captured at.
fn size(ui: &UiTree) -> (u32, u32) {
    let desc = ui.desc();
    (desc.width as u32, desc.height as u32)
}

fn render(device: &Device, ui: &UiTree) -> Vec<u8> {
    let (w, h) = size(ui);
    let target = device
        .create_texture(&TextureDesc::d2(
            "test.ui.golden",
            w,
            h,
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
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let gpu = render(&device, ui);
    assert!(device.take_validation_errors().is_empty());

    let (w, h) = size(ui);
    let mut canvas = Canvas::new(w, h, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let cpu: Vec<u8> = canvas.pixels.iter().flatten().copied().collect();
    let (worst, over) = diff(&gpu, &cpu);
    assert_eq!(over, 0, "{name}: GPU and canvas differ, worst {worst}");

    against_golden(&device, name, &gpu, (w, h));
}

/// On a software driver, compares RGBA8 `pixels` with golden `name`, or writes it when
/// blessing.
fn against_golden(device: &Device, name: &str, gpu: &[u8], (w, h): (u32, u32)) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = golden_path(name);
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::save_buffer(&path, gpu, w, h, image::ColorType::Rgba8).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()))
        .to_rgba8();
    assert_eq!(golden.dimensions(), (w, h), "{name}: golden size");
    let (worst, over) = diff(gpu, golden.as_raw());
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

/// The session browser (UI-09) on the sample sessions and party, focus on the second session.
#[test]
fn session_browser_matches_its_golden() {
    let mut ui = UiTree::new(UiRootDesc {
        width: SAMPLE_BROWSER_WIDTH as f32,
        height: SAMPLE_BROWSER_HEIGHT as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(BROWSER_STYLE).unwrap();
    add_browser_strings(&mut ui, "en").unwrap();
    let mut screen = SessionBrowserScreen::new(BrowserStyle::default());
    screen.show(&mut ui, &sample_session_browser()).unwrap();
    let mut driver = UiDriver::new(ui, ReactiveCx::new());
    driver.press(UiKey::Down);
    assert_eq!(
        driver.text(".sessions-row:focus")[0].1,
        "Session A  Co-op  eu-west  3/8  48 ms"
    );
    assert_eq!(driver.tree.strings().take_missing(), []);
    check("session_browser", &driver.tree);
}

#[test]
fn sample_hud_matches_its_golden() {
    let driver = UiDriver::new(sample_hud(font(), W, H).unwrap(), ReactiveCx::new());
    let (boxes, glyphs, _, _) = driver.tree.draw_list().stats();
    assert!(boxes >= 3 && glyphs >= 5, "{boxes} boxes, {glyphs} glyphs");
    check("sample_hud", &driver.tree);
}

/// Draws `ui` on an `Rgba16Float` target at paper white `nits` and reads it back.
fn render_hdr(device: &Device, ui: &UiTree, nits: Option<f32>) -> Vec<[f32; 4]> {
    let target = device
        .create_texture(&TextureDesc::d2(
            "test.ui.hdr",
            W,
            H,
            Format::Rgba16Float,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let mut gpu = UiRenderer::new(device, Format::Rgba16Float).unwrap();
    gpu.set_paper_white(nits);
    gpu.render(ui, target, Some(Color::BLACK)).unwrap();
    device.read_texture_f32(target).unwrap()
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[test]
fn sample_hud_on_an_hdr_target_is_scaled_to_paper_white() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let driver = UiDriver::new(sample_hud(font(), W, H).unwrap(), ReactiveCx::new());
    let sdr = render_hdr(&device, &driver.tree, None);
    let hdr = render_hdr(&device, &driver.tree, Some(200.0));
    assert!(device.take_validation_errors().is_empty());

    // 200 nits over scRGB's 80: every colour 2.5 times as bright, coverage unchanged.
    let mut brightest = 0.0_f32;
    for (a, b) in sdr.iter().zip(&hdr) {
        for c in 0..3 {
            let want = a[c] * 2.5;
            assert!(
                (b[c] - want).abs() <= 0.004 * want.max(1.0),
                "{} vs {want}",
                b[c]
            );
            brightest = brightest.max(b[c]);
        }
        assert!((a[3] - b[3]).abs() < 1e-3);
    }
    assert!(brightest > 1.0, "white goes above SDR white: {brightest}");

    // At paper white 80 the frame is the SDR UI in linear light; its golden is the frame
    // encoded back to sRGB.
    let encoded: Vec<u8> = sdr
        .iter()
        .flat_map(|p| {
            let rgb = [p[0], p[1], p[2]].map(|c| linear_to_srgb(c.clamp(0.0, 1.0)));
            [rgb[0], rgb[1], rgb[2], p[3].clamp(0.0, 1.0)].map(|c| (c * 255.0).round() as u8)
        })
        .collect();
    against_golden(&device, "sample_hud_hdr", &encoded, (W, H));
}

/// A 16×16 map: a grey grid with a yellow patch north-east of the middle and a red one to the
/// south.
fn rotated_minimap() -> UiTree {
    let mut ui = UiTree::new(euc_ui::UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(
        "Minimap { width: 120; height: 120; margin: 20; padding: 0; background: #101418; border-width: 2; border-color: #c0c8d0; color: #ffffff; accent-color: #40e040; }",
    )
    .unwrap();
    let (_, screen) = ui.push_screen(euc_ui::ScreenLayer::Hud);
    ui.set_style(screen, "align-items", "start");
    ui.set_style(screen, "padding", "0");
    let mut rgba = Vec::new();
    for y in 0..16 {
        for x in 0..16 {
            rgba.extend(match (x, y) {
                (10..=11, 4..=5) => [255, 220, 0, 255],
                (7..=8, 12..=13) => [220, 40, 40, 255],
                _ if (x + y) % 2 == 0 => [70, 80, 90, 255],
                _ => [50, 58, 66, 255],
            });
        }
    }
    let image = ui.images_mut().add(16, 16, rgba).unwrap();
    let frame = euc_ui::MapFrame {
        origin: (0.0, 0.0),
        size_m: (160.0, 160.0),
    };
    let node = ui
        .insert(
            screen,
            euc_ui::Minimap::new(Some(image), frame).rotating().round(),
        )
        .unwrap();
    let marker = |x, z, clamp| euc_ui::MapMarker {
        x,
        z,
        shape: euc_ui::MarkerShape::Dot,
        color: None,
        clamp,
    };
    ui.set_prop(
        node,
        "view",
        euc_ui::PropValue::Hud(euc_ui::HudData::Map(euc_ui::MapView {
            player: (80.0, 80.0),
            heading: 30.0,
            range_m: 60.0,
            markers: vec![marker(110.0, 50.0, false), marker(400.0, 80.0, true)],
        })),
    );
    ui.update(&mut ReactiveCx::new(), &euc_ui::UiFrameInput::default());
    ui
}

#[test]
fn rotated_round_minimap_matches_its_golden() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let ui = rotated_minimap();
    let gpu = render(&device, &ui);
    assert!(device.take_validation_errors().is_empty());
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let cpu: Vec<u8> = canvas.pixels.iter().flatten().copied().collect();
    // The turn's sine and cosine can differ in the last bit between the GPU and the CPU, which
    // moves a texel edge by a pixel here and there.
    let (worst, over) = diff(&gpu, &cpu);
    assert!(
        over <= 12,
        "GPU and canvas differ at {over} pixels, worst {worst}"
    );
    against_golden(&device, "rotated_minimap", &gpu, (W, H));
}

/// A card with a soft `box-shadow` over a lit background, whose title inherits the card's
/// colour and whose body text is sized in `em` (UI-05).
fn shadowed_card() -> UiTree {
    let mut ui = UiTree::new(euc_ui::UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(
        ".card { width: 200; padding: 1em; gap: 0.5em; font-size: 20; color: #ffd24a; background: #2b3140; corner-radius: 10; box-shadow: 6 8 14 2 #000000c0; }\n\
         .card .body { font-size: 0.7em; color: #e8eaf0; }",
    )
    .unwrap();
    let (_, screen) = ui.push_screen(euc_ui::ScreenLayer::Hud);
    ui.set_style(screen, "align-items", "start");
    ui.set_style(screen, "padding", "40");
    ui.set_style(screen, "background", "#5a6a80");
    let card = ui.insert(screen, euc_ui::Panel).unwrap();
    ui.add_class(card, "card");
    ui.insert(
        card,
        euc_ui::Text::new(euc_ui::TextSource::Raw("Shadow".into())),
    )
    .unwrap();
    let body = ui
        .insert(
            card,
            euc_ui::Text::new(euc_ui::TextSource::Raw("Soft edge".into())),
        )
        .unwrap();
    ui.add_class(body, "body");
    ui.update(&mut ReactiveCx::new(), &euc_ui::UiFrameInput::default());
    ui
}

#[test]
fn box_shadow_matches_its_golden() {
    let ui = shadowed_card();
    let shadows = ui
        .draw_list()
        .cmds
        .iter()
        .filter(|c| matches!(c, euc_ui::DrawCmd::BoxShadow { .. }))
        .count();
    assert_eq!(shadows, 1);
    // The shadow's Gaussian is the same f32 maths on both sides: within one level everywhere
    // on a software adapter. A hardware GPU's `exp` and division are approximate, so there the
    // bound is the goldens' tolerance.
    if let Some(device) = Device::headless_for_test() {
        let bound = if device.info().device_type == DeviceType::Cpu {
            1
        } else {
            TOLERANCE
        };
        let gpu = render(&device, &ui);
        let mut canvas = Canvas::new(W, H, Color::BLACK);
        canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
        let cpu: Vec<u8> = canvas.pixels.iter().flatten().copied().collect();
        let (worst, _) = diff(&gpu, &cpu);
        assert!(worst <= bound, "GPU and canvas differ by {worst} levels");
    }
    check("box_shadow", &ui);
}

/// A HUD-sized tree with the engine font over a mid-grey ground.
fn moving_tree(layer: euc_ui::ScreenLayer) -> (UiTree, euc_ui::UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    let (_, screen) = ui.push_screen(layer);
    ui.set_style(screen, "background", "#5a6a80");
    ui.set_style(screen, "padding", "20");
    ui.set_style(screen, "gap", "12");
    ui.set_style(screen, "align-items", "start");
    (ui, screen)
}

/// Numbers out of the world (UI-41): one just hit, a critical, one half risen in a colour of its
/// own with a message, and one fading.
#[test]
fn floating_numbers_match_their_golden() {
    use euc_math::{DVec3, WorldPos};
    let (mut ui, screen) = moving_tree(euc_ui::ScreenLayer::World);
    let mut table = euc_ui::StringTable::new("en");
    table.insert("t.heal", "+{$n :integer}").unwrap();
    ui.strings_mut().add(table);
    let mut cx = ReactiveCx::new();
    let mut desc = euc_ui::PopDesc::default();
    desc.looks.push(euc_ui::PopLook {
        color: Some(Color::rgba8(120, 230, 120, 255)),
        group: 1,
        message: Some(euc_ui::LocKey::from_id("t.heal")),
        ..euc_ui::PopLook::default()
    });
    let mut pops = euc_ui::NumberPops::new(&mut cx, desc);
    let node = ui
        .insert(screen, euc_ui::FloatingNumbers::default())
        .unwrap();
    pops.bind(&mut ui, &cx, node).unwrap();
    let at = |x: f64| WorldPos(DVec3 { x, y: 0.0, z: 5.0 });
    pops.add(1, at(0.2), 36.0, 0);
    pops.tick(0.35);
    pops.add(2, at(0.4), 250.0, 2);
    pops.tick(0.35);
    pops.add(3, at(0.6), 1840.0, 1);
    pops.tick(0.05);
    pops.add(4, at(0.85), 12.0, 0);
    let view = euc_ui::ProjectionDesc::new(
        euc_ui::Rect::new(0.0, 0.0, W as f32, H as f32),
        WorldPos::ORIGIN,
    );
    pops.show(&mut cx, &view, false, |p| {
        Some(euc_ui::Projected {
            x: p.0.x as f32 * W as f32,
            y: H as f32 * 0.6,
            depth: 5.0,
        })
    });
    ui.update(&mut cx, &euc_ui::UiFrameInput::default());
    check("floating_numbers", &ui);
}

/// A counter part way through its count (UI-43), in a banner part way through its keyframes
/// (UI-42), so its panel, border and text are all faded alike.
#[test]
fn counter_matches_its_golden() {
    let (mut ui, screen) = moving_tree(euc_ui::ScreenLayer::Hud);
    ui.strings_mut().add(euc_ui::StringTable::new("en"));
    ui.add_style_sheet(
        "@keyframes in { from { opacity: 0; transform: translate(-40, 0); } to { opacity: 1; } }
         .banner { animation: in 1s; border-width: 2; border-color: #ffd24a; }
         Counter { font-size: 40; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    for class in ["banner", "still"] {
        let panel = ui.insert(screen, euc_ui::Panel).unwrap();
        ui.add_class(panel, class);
        let node = ui.insert(panel, euc_ui::Counter::new(0.0)).unwrap();
        ui.set_prop(node, "seconds", euc_ui::PropValue::Float(1.0));
        ui.set_prop(node, "value", euc_ui::PropValue::Int(12_500));
    }
    ui.update(&mut cx, &euc_ui::UiFrameInput::default());
    ui.advance(0.5);
    ui.update(&mut cx, &euc_ui::UiFrameInput::default());
    check("counter", &ui);
}

/// A reel between two items (UI-43), with images, labels and tile colours.
#[test]
fn reel_matches_its_golden() {
    let (mut ui, screen) = moving_tree(euc_ui::ScreenLayer::Hud);
    ui.add_style_sheet("Reel { min-width: 0; width: 100%; height: 110; padding: 6; }")
        .unwrap();
    let mut rgba = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            let lit = (x + y) % 4 < 2;
            rgba.extend(if lit {
                [255, 220, 90, 255]
            } else {
                [70, 50, 20, 255]
            });
        }
    }
    let image = ui.images_mut().add(8, 8, rgba).unwrap();
    let items = (0..6)
        .map(|i| euc_ui::ReelItem {
            image: (i % 2 == 0).then_some(image),
            color: (i % 3 == 0).then_some(Color::rgba8(130, 60, 160, 255)),
            ..euc_ui::ReelItem::new(euc_ui::TextSource::Raw(format!("Item {i}")))
        })
        .collect();
    let mut cx = ReactiveCx::new();
    let node = ui.insert(screen, euc_ui::Reel::new(items)).unwrap();
    ui.set_prop(node, "stop", euc_ui::PropValue::Int(2));
    ui.update(&mut cx, &euc_ui::UiFrameInput::default());
    ui.advance(1.93);
    ui.update(&mut cx, &euc_ui::UiFrameInput::default());
    check("reel", &ui);
}
