//! Distance-field glyphs (UI-10): which text draws from fields, and fields on the GPU against
//! the canvas (lavapipe here; each GPU test returns early with no adapter).

use std::path::Path;

use euc_reflect::settings::SettingValue;
use euc_rhi::{Device, Format, TextureDesc, TextureUsage};
use euc_ui::{
    Canvas, Color, DrawCmd, ReactiveCx, Rect, ScreenLayer, Text, TextSource, UiFrameHandle,
    UiFrameInput, UiRenderer, UiRootDesc, UiSettings, UiTree,
};

const W: u32 = 160;
const H: u32 = 120;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

/// A HUD with one text per `(class, text)`, styled by `sheet`.
fn tree(sheet: &str, texts: &[(&str, &str)]) -> UiTree {
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(sheet).unwrap();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.set_style(hud, "padding", "4");
    for (class, text) in texts {
        let node = ui
            .insert(hud, Text::new(TextSource::Raw((*text).into())))
            .unwrap();
        ui.add_class(node, class);
    }
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    ui
}

/// (field glyphs, coverage glyphs) in the frame.
fn kinds(ui: &UiTree) -> (usize, usize) {
    let cmds = &ui.draw_list().cmds;
    (
        cmds.iter()
            .filter(|c| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur == 0.0))
            .count(),
        cmds.iter()
            .filter(|c| matches!(c, DrawCmd::Glyph { .. }))
            .count(),
    )
}

#[test]
fn text_at_the_threshold_and_above_draws_from_fields() {
    let small = tree("Text { font-size: 16; padding: 0; }", &[("a", "Ready")]);
    assert_eq!(kinds(&small), (0, 5));
    let large = tree("Text { font-size: 24; padding: 0; }", &[("a", "Ready")]);
    assert_eq!(kinds(&large), (5, 0));
    // One field per glyph, whatever the size.
    let both = tree(
        ".a { font-size: 30; } .b { font-size: 90; } Text { padding: 0; }",
        &[("a", "Ab"), ("b", "Ab")],
    );
    assert_eq!(kinds(&both), (4, 0));
    let fields = both
        .text()
        .atlas()
        .pages()
        .iter()
        .filter(|p| p.channels() == 4)
        .count();
    assert_eq!(fields, 1);
}

#[test]
fn text_rendering_forces_either_way_and_is_inherited() {
    let ui = tree(
        "Screen { text-rendering: geometricPrecision; } \
         .hinted { text-rendering: optimizeLegibility; font-size: 40; } \
         Text { font-size: 14; padding: 0; }",
        &[("plain", "Go"), ("hinted", "Go")],
    );
    assert_eq!(kinds(&ui), (2, 2));
}

#[test]
fn the_threshold_setting_reaches_the_tree() {
    let mut ui = tree("Text { font-size: 30; padding: 0; }", &[("a", "Ready")]);
    assert_eq!(kinds(&ui), (5, 0));
    let settings = UiSettings::from_settings(|k| match k {
        "ui.msdf.min_px" => Some(SettingValue::Int(32)),
        _ => None,
    });
    // The tree has no string tables, so the system locale is an error; the rest applies.
    let _ = settings.apply(&mut ui, 1.0);
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    assert_eq!(kinds(&ui), (0, 5), "30 px is now below the threshold");
    // The UI scale counts: 30 px at 1.25 is 37.5 px.
    let settings = UiSettings {
        scale: 1.25,
        ..settings
    };
    let _ = settings.apply(&mut ui, 1.0);
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    assert_eq!(kinds(&ui), (5, 0));
}

#[test]
fn field_text_scaled_by_a_transform_keeps_one_pixel_edges() {
    let ui = tree(
        "Text { font-size: 12; padding: 0; text-rendering: geometricPrecision; } \
         .big { transform: scale(5); text-align: center; margin: 46 0 0 0; }",
        &[("big", "I")],
    );
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    // Across the stem of the scaled "I", the ramp from dark to lit is about one pixel wide,
    // not five.
    let row = H / 2;
    let lit: Vec<u8> = (0..W).map(|x| canvas.pixel(x, row)[0]).collect();
    let top = u32::from(*lit.iter().max().unwrap());
    let partial = lit
        .iter()
        .filter(|v| u32::from(**v) * 12 > top && u32::from(**v) * 20 < top * 19)
        .count();
    let full = lit
        .iter()
        .filter(|v| u32::from(**v) * 20 >= top * 19)
        .count();
    assert!(full >= 3, "the stem is several pixels wide: {lit:?}");
    assert!(partial <= 4, "two edges of about a pixel each: {lit:?}");
}

#[test]
fn field_shadows_are_soft_and_under_every_glyph() {
    let ui = tree(
        "Text { color: #ffffff; font-size: 32; padding: 0; text-shadow: 2 3 3 #000000; }",
        &[("a", "HUD 40")],
    );
    let cmds = &ui.draw_list().cmds;
    let is_shadow = |c: &DrawCmd| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur > 0.0);
    let first_glyph = cmds
        .iter()
        .position(|c| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur == 0.0))
        .unwrap();
    let shadows = cmds.iter().filter(|c| is_shadow(c)).count();
    assert_eq!(shadows, 5);
    assert_eq!(
        cmds[..first_glyph].iter().filter(|c| is_shadow(c)).count(),
        5
    );

    let grey = Color::rgba8(128, 128, 128, 255);
    let mut c = Canvas::new(W, H, grey);
    c.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let (mut dark, mut soft, mut white) = (0, 0, 0);
    for p in &c.pixels {
        match p[0] {
            0..=20 => dark += 1,
            21..=110 => soft += 1,
            250..=255 => white += 1,
            _ => {}
        }
    }
    assert!(white > 20, "the text stays white over its shadow: {white}");
    assert!(soft > 100 && soft > dark, "{soft} soft, {dark} dark");
}

#[test]
fn field_glyphs_and_their_shadows_match_the_canvas() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for blur in [4, 14] {
        match_the_canvas(&device, blur);
    }
}

fn match_the_canvas(device: &Device, blur: u32) {
    let ui = tree(
        &format!(
            "Text {{ color: #ffe08a; padding: 0; }} \
             .title {{ font-size: 40; text-shadow: 2 3 {blur} #000000c0; }} \
             .hard {{ font-size: 26; text-shadow: 1 1 #203040; }} \
             .zoom {{ font-size: 11; text-rendering: geometricPrecision; transform: scale(2.5); }}"
        ),
        &[("title", "Ag&8"), ("hard", "Wq%"), ("zoom", "R@j")],
    );
    let cmds = &ui.draw_list().cmds;
    let soft = cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur > 0.0))
        .count();
    assert_eq!(soft, 4, "a soft shadow per title glyph");
    assert_eq!(kinds(&ui).1, 0);

    let grey = Color::rgba8(70, 90, 120, 255);
    let mut canvas = Canvas::new(W, H, grey);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let frame = UiFrameHandle::new();
    frame.submit(&ui);
    let mut gpu = UiRenderer::new(device, Format::Rgba8Unorm).unwrap();
    let out = device
        .create_texture(&TextureDesc::d2(
            "test.ui.fields",
            W,
            H,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    gpu.render_frame(&frame, out, Some(grey)).unwrap();
    let image = device.read_texture_rgba8(out).unwrap();
    let mut worst = 0;
    let mut over = 0;
    let mut inked = 0;
    for (i, want) in canvas.pixels.iter().enumerate() {
        let got = &image[i * 4..i * 4 + 4];
        let d = (0..4).map(|c| got[c].abs_diff(want[c])).max().unwrap_or(0);
        worst = worst.max(d);
        over += usize::from(d > 2);
        inked += usize::from(want[..3] != grey.to_rgba8()[..3]);
    }
    eprintln!("field glyphs, GPU vs canvas: worst {worst} levels over {inked} inked pixels");
    assert!(inked > 500, "the text drew: {inked}");
    assert_eq!(over, 0, "pixels more than 2 levels off; worst {worst}");
    assert!(device.take_validation_errors().is_empty());
}

/// The shadows of the frame's glyphs alone, on a white page.
fn shadows_alone(ui: &UiTree) -> (Canvas, Vec<Rect>) {
    let mut list = ui.draw_list().clone();
    list.cmds
        .retain(|c| matches!(c, DrawCmd::FieldGlyph { blur, .. } if *blur > 0.0));
    let boxes = list
        .cmds
        .iter()
        .map(|c| match c {
            DrawCmd::FieldGlyph { rect, .. } => *rect,
            _ => unreachable!(),
        })
        .collect();
    let mut canvas = Canvas::new(W, H, Color::rgba8(255, 255, 255, 255));
    canvas.draw(&list, ui.text().atlas(), ui.images());
    (canvas, boxes)
}

/// However wide its blur, a glyph's shadow is gone before its box ends (UI-50).
#[test]
fn a_wide_shadow_never_shows_its_glyphs_box() {
    for (size, blur) in [(24, 8), (40, 4), (40, 14), (64, 30)] {
        let ui = tree(
            &format!(
                "Text {{ color: #ffffff; font-size: {size}; padding: 0; \
                 text-shadow: 20 20 {blur} #000000; }}"
            ),
            &[("a", "O")],
        );
        let (canvas, boxes) = shadows_alone(&ui);
        let [b] = boxes[..] else {
            panic!("one glyph: {boxes:?}");
        };
        // The first and last pixels whose centres are in the box.
        let ends = |low: f32, len: f32| {
            let (first, past) = ((low - 0.5).ceil(), (low + len - 0.5).ceil());
            (first as u32, past as u32 - 1)
        };
        let ((x0, x1), (y0, y1)) = (ends(b.x, b.w), ends(b.y, b.h));
        assert!(x1 < W && y1 < H, "the box is on the canvas: {b:?}");
        let edge = (x0..=x1)
            .flat_map(|x| [(x, y0), (x, y1)])
            .chain((y0..=y1).flat_map(|y| [(x0, y), (x1, y)]));
        let darkest = edge.map(|(x, y)| canvas.pixel(x, y)[0]).min().unwrap();
        // At 24 px a pixel is two texels, so the last one is a little inside the box's edge.
        let clear = if size == 24 { 248 } else { 255 };
        assert!(
            darkest >= clear,
            "{size} px with a blur of {blur}: a box shows"
        );
        let greys = canvas
            .pixels
            .iter()
            .filter(|p| (20..=235).contains(&p[0]))
            .count();
        assert!(greys > 100, "{size} px, blur {blur}: still soft, {greys}");
    }
}
