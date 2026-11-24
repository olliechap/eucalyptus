//! Bitmap fonts in the widget tree: picked by `font-family`, scaled by whole pixels, drawn the
//! same by the CPU canvas and the GPU. The font is generated, never one from a pack.

use euc_rhi::{Device, Format, TextureDesc, TextureUsage};
use euc_ui::{
    sample_bitmap_font, sample_glyph_ink, Canvas, Color, DrawCmd, ReactiveCx, Rect, ScreenLayer,
    Text, TextAlign, TextSource, UiFrameHandle, UiFrameInput, UiRenderer, UiRootDesc, UiTree,
    SAMPLE_GLYPH,
};

const W: u32 = 96;
const H: u32 = 48;

/// A tree with the generated font as `pixel` and one centred line of `text` at `size` pixels.
fn tree(text: &str, size: f32) -> UiTree {
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    let (desc, image) = sample_bitmap_font();
    ui.text_system()
        .add_bitmap_font("pixel", desc, &image)
        .unwrap();
    ui.add_style_sheet(&format!(
        "Screen {{ align-items: center; justify-content: center; }} \
         Text {{ font-family: pixel, sans-serif; font-size: {size}; color: #ffffff; padding: 0; }}"
    ))
    .unwrap();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.insert(hud, Text::new(TextSource::Raw(text.into())))
        .unwrap();
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    ui
}

fn glyph_rects(ui: &UiTree) -> Vec<Rect> {
    ui.draw_list()
        .cmds
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Glyph { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn bitmap_text_snaps_to_pixels() {
    // 17 px rounds to twice the 8 px glyph; "Hi o" is 64 px wide, centred in an odd 96 - 64.
    let ui = tree("Hi o", 17.0);
    let rects = glyph_rects(&ui);
    assert_eq!(rects.len(), 3, "the space has no ink");
    for r in &rects {
        assert_eq!((r.w, r.h), (16.0, 16.0));
        assert_eq!((r.x.fract(), r.y.fract()), (0.0, 0.0), "{r:?}");
    }
    assert_eq!(rects[1].x - rects[0].x, 16.0);
    assert_eq!(rects[2].x - rects[0].x, 48.0);

    let mut ui = ui;
    let text = ui.text_system();
    let pixel = text
        .find_font(&["Pixel".to_string()], Some(700))
        .expect("found by name");
    assert!(text.is_bitmap(pixel));
    assert_eq!(text.font_family(pixel), Some("pixel"));
    assert_eq!(text.line_height_in(Some(pixel), 17.0), 16.0);
    assert_eq!(text.line_height_in(Some(pixel), 2.0), 8.0, "never below 1x");
    let layout = text.layout_in(Some(pixel), "ab cd ef", 24.0, Some(130.0), TextAlign::Start);
    assert_eq!(
        layout.lines.len(),
        2,
        "wraps at the space before the sixth cell"
    );
    assert_eq!(layout.width, 120.0);
    assert!(layout
        .lines
        .iter()
        .flat_map(|l| &l.glyphs)
        .all(|g| g.x.fract() == 0.0 && g.x % 24.0 == 0.0 && g.dy == 0.0));
    text.layout_in(Some(pixel), "é", 8.0, None, TextAlign::Start);
    assert_eq!(text.take_missing(), vec!['é']);
}

#[test]
fn a_bad_bitmap_font_is_an_error() {
    let mut ui = tree("", 8.0);
    let text = ui.text_system();
    let (desc, image) = sample_bitmap_font();
    assert!(text
        .add_bitmap_font("short", desc.clone(), &image[..image.len() - 4])
        .is_err());
    let mut zero = desc.clone();
    zero.glyph_w = 0;
    assert!(text.add_bitmap_font("zero", zero, &image).is_err());
    let mut past = desc.clone();
    past.map.push(('é', 999));
    assert!(text.add_bitmap_font("past", past, &image).is_err());
    let mut mapped = desc;
    mapped.map.push(('é', 'e' as u16 - ' ' as u16));
    let id = text.add_bitmap_font("mapped", mapped, &image).unwrap();
    let layout = text.layout_in(Some(id), "é", 8.0, None, TextAlign::Start);
    assert_eq!(layout.lines[0].glyphs.len(), 1);
    assert!(text.take_missing().is_empty());
}

/// The canvas a line of `text` at 2x should give: each glyph texel a 2x2 block of white.
fn expected(text: &str, origin: (u32, u32)) -> Vec<[u8; 4]> {
    let mut out = vec![[0, 0, 0, 255]; (W * H) as usize];
    let s = 2;
    for (i, ch) in text.chars().enumerate() {
        for y in 0..SAMPLE_GLYPH * s {
            for x in 0..SAMPLE_GLYPH * s {
                if sample_glyph_ink(ch, x / s, y / s) {
                    let px = origin.0 + i as u32 * SAMPLE_GLYPH * s + x;
                    let py = origin.1 + y;
                    out[(py * W + px) as usize] = [255; 4];
                }
            }
        }
    }
    out
}

#[test]
fn the_canvas_draws_the_generated_font_texel_for_texel() {
    let text = "Ag9~";
    let ui = tree(text, 16.0);
    let first = glyph_rects(&ui)[0];
    // 64 px of text centred in 96 x 48.
    assert_eq!((first.x, first.y), (16.0, 16.0));
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let want = expected(text, (16, 16));
    let wrong = canvas
        .pixels
        .iter()
        .zip(&want)
        .filter(|(got, want)| got != want)
        .count();
    assert_eq!(wrong, 0, "pixels that differ from the generated font");
}

#[test]
fn the_gpu_draws_bitmap_text_as_the_canvas_does() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let ui = tree("Ag9~", 16.0);
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());

    let frame = UiFrameHandle::new();
    frame.submit_parts(ui.draw_list(), ui.text().atlas(), ui.images());
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = device
        .create_texture(&TextureDesc::d2(
            "test.ui.bitmap",
            W,
            H,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let image = device.read_texture_rgba8(out).unwrap();
    let worst = canvas
        .pixels
        .iter()
        .enumerate()
        .flat_map(|(i, want)| (0..4).map(move |c| (i, c, want[c])))
        .map(|(i, c, want)| image[i * 4 + c].abs_diff(want))
        .max()
        .unwrap_or(0);
    assert_eq!(worst, 0, "bitmap glyphs are one atlas texel per pixel");
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn the_sample_menu_grows_to_fit_a_bitmap_font() {
    let font = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .unwrap();
    let mut ui = euc_ui::sample_menu(font, 320, 240).unwrap();
    let (desc, image) = sample_bitmap_font();
    ui.text_system()
        .add_bitmap_font("pixel", desc, &image)
        .unwrap();
    ui.add_style_sheet("* { font-family: pixel; }").unwrap();
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    let toggle = ui.find("#subtitles")[0];
    let rect = ui.layout_rect(toggle).unwrap();
    // 14 px rounds to 2x: nine 16 px cells, then the box's two 14 px marks, inside the padding.
    assert!(rect.w >= 9.0 * 16.0 + 2.0 * 14.0, "{rect:?}");
    let label_end = glyph_rects(&ui)
        .iter()
        .filter(|g| g.y >= rect.y && g.y < rect.bottom())
        .map(|g| g.right())
        .fold(0.0f32, f32::max);
    assert!(label_end <= rect.right() - 14.0, "{label_end} vs {rect:?}");
}
