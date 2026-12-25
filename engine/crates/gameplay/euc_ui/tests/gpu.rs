//! The UI on the GPU, checked against the CPU rasteriser on whatever adapter is present
//! (lavapipe here). Each test returns early when there is no adapter.

use std::path::Path;

use euc_math::WorldPos;
use euc_renderer::{
    FrameInput, PipelineKind, Renderer, RendererDesc, RendererSettings, SpriteFeature, View, ViewId,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};
use euc_ui::{
    Canvas, Color, DrawCmd, DrawList, ImageStore, ReactiveCx, Rect, ScreenLayer, Text, TextSource,
    UiFeature, UiFrameHandle, UiFrameInput, UiRenderError, UiRenderer, UiRootDesc, UiTree,
};

const W: u32 = 128;
const H: u32 = 96;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

/// A tree with one line of text, laid out and painted.
fn text_tree(text: &str) -> UiTree {
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet("Text { color: #f0e68c; font-size: 16; padding: 0; }")
        .unwrap();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.set_style(hud, "padding", "4");
    ui.insert(hud, Text::new(TextSource::Raw(text.into())))
        .unwrap();
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    ui
}

/// A 4×4 image: a checker of opaque red and half-transparent blue.
fn checker(images: &mut ImageStore) -> euc_ui::ImageId {
    let mut rgba = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            if (x + y) % 2 == 0 {
                rgba.extend([255, 0, 0, 255]);
            } else {
                rgba.extend([0, 0, 255, 128]);
            }
        }
    }
    images.add(4, 4, rgba).unwrap()
}

/// Every kind of command: a box, a rounded box with a border, a disc, a ring, an image, a line
/// of text, a translucent box and nested clips. Coordinates are not all whole pixels.
fn scene(images: &mut ImageStore, glyphs: &DrawList) -> DrawList {
    let mut list = DrawList::new();
    let image = checker(images);
    list.push(DrawCmd::Rect {
        rect: Rect::new(2.0, 40.0, 30.0, 20.0),
        color: Color::rgba8(40, 120, 200, 255),
    });
    list.push(DrawCmd::RoundedRect {
        rect: Rect::new(36.5, 30.25, 40.0, 28.5),
        radius: 9.0,
        color: Color::rgba8(30, 160, 90, 255),
        border_width: 2.5,
        border_color: Color::rgba8(250, 250, 250, 255),
    });
    list.push(DrawCmd::Circle {
        center: (98.3, 44.6),
        radius: 11.2,
        color: Color::rgba8(255, 210, 74, 255),
        stroke: 0.0,
    });
    list.push(DrawCmd::Circle {
        center: (98.0, 44.0),
        radius: 15.0,
        color: Color::rgba8(255, 255, 255, 200),
        stroke: 2.0,
    });
    list.push(DrawCmd::Image {
        rect: Rect::new(8.0, 66.0, 16.0, 16.0),
        image,
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        tint: Color::rgba(1.0, 1.0, 1.0, 0.9),
    });
    list.push(DrawCmd::Rect {
        rect: Rect::new(20.0, 50.0, 30.0, 25.0),
        color: Color::rgba8(255, 0, 128, 100),
    });
    list.push(DrawCmd::PushClip(Rect::new(60.0, 64.0, 40.0, 20.0)));
    list.push(DrawCmd::PushClip(Rect::new(50.0, 70.0, 30.0, 30.0)));
    list.push(DrawCmd::RoundedRect {
        rect: Rect::new(40.0, 60.0, 80.0, 40.0),
        radius: 6.0,
        color: Color::rgba8(200, 60, 60, 255),
        border_width: 0.0,
        border_color: Color::TRANSPARENT,
    });
    list.push(DrawCmd::PopClip);
    list.push(DrawCmd::Rect {
        rect: Rect::new(85.0, 60.0, 30.0, 30.0),
        color: Color::rgba8(60, 60, 200, 255),
    });
    list.push(DrawCmd::PopClip);
    list.cmds.extend(glyphs.cmds.iter().cloned());
    list
}

fn target(device: &Device, format: Format) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "test.ui.target",
            W,
            H,
            format,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap()
}

/// Largest per-channel difference and how many pixels differ by more than `tolerance`.
fn compare(gpu: &[u8], canvas: &Canvas, tolerance: u8) -> (u8, usize) {
    let mut worst = 0;
    let mut over = 0;
    for (i, want) in canvas.pixels.iter().enumerate() {
        let got = &gpu[i * 4..i * 4 + 4];
        let d = (0..4).map(|c| got[c].abs_diff(want[c])).max().unwrap_or(0);
        worst = worst.max(d);
        if d > tolerance {
            over += 1;
        }
    }
    (worst, over)
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2], image[i + 3]]
}

#[test]
fn the_gpu_matches_the_canvas_at_every_pixel() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let text = text_tree("Ag UI 0123");
    let mut images = ImageStore::new();
    let list = scene(&mut images, text.draw_list());
    let (_, glyphs, image_count, clips) = list.stats();
    assert!(glyphs >= 8 && image_count == 1 && clips == 2);

    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(&list, text.text().atlas(), &images);

    let frame = UiFrameHandle::new();
    frame.submit_parts(&list, text.text().atlas(), &images);
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let image = device.read_texture_rgba8(out).unwrap();

    let (worst, over) = compare(&image, &canvas, 2);
    let exact = canvas
        .pixels
        .iter()
        .enumerate()
        .filter(|(i, p)| image[i * 4..i * 4 + 4] == p[..])
        .count();
    eprintln!(
        "GPU vs canvas: worst {worst} levels, {exact} of {} pixels exact",
        canvas.pixels.len()
    );
    assert_eq!(over, 0, "pixels more than 2 levels off; worst {worst}");
    assert!(worst <= 2, "worst {worst}");
    let stats = gpu.stats();
    assert_eq!(
        stats.instances as usize,
        list.len() - 4,
        "one quad per shape"
    );
    assert!(
        stats.draw_calls <= 3,
        "shapes, the image and the glyph page batch: {}",
        stats.draw_calls
    );
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn glyph_shadows_and_arcs_match_the_canvas() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut ui = UiTree::new(UiRootDesc {
        width: W as f32,
        height: H as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    ui.add_style_sheet(
        ".hud Text { color: #ffffff; font-size: 22; padding: 0; text-shadow: 1 2 2.5 #000000c0; }",
    )
    .unwrap();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.add_class(hud, "hud");
    ui.set_style(hud, "padding", "4");
    ui.insert(hud, Text::new(TextSource::Raw("Grip 7".into())))
        .unwrap();
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());

    let mut list = ui.draw_list().clone();
    let (_, glyphs, _, _) = list.stats();
    assert!(glyphs >= 10, "glyphs and their shadows: {glyphs}");
    let ring = |sweep: f32, start: f32, color: Color| DrawCmd::Arc {
        center: (70.4, 62.3),
        radius: 18.0,
        width: 6.5,
        start,
        sweep,
        color,
    };
    list.push(ring(
        std::f32::consts::TAU,
        0.0,
        Color::rgba8(255, 255, 255, 64),
    ));
    list.push(ring(2.2, 0.0, Color::rgba8(63, 208, 212, 255)));
    list.push(ring(0.9, 4.0, Color::rgba8(255, 90, 79, 230)));
    list.push(DrawCmd::Arc {
        center: (112.0, 80.0),
        radius: 9.0,
        width: 3.0,
        start: -1.0,
        sweep: 5.0,
        color: Color::WHITE,
    });
    // Strokes, as hit markers and map arrows draw them: diagonal, axis-aligned and a dot.
    for (from, to, width) in [
        ((10.3, 70.2), (30.7, 88.9), 2.0),
        ((40.0, 90.5), (60.0, 90.5), 3.5),
        ((100.2, 20.1), (100.2, 20.1), 4.0),
    ] {
        list.push(DrawCmd::Line {
            from,
            to,
            width,
            color: Color::rgba8(250, 200, 40, 220),
        });
    }

    let grey = Color::rgba8(90, 110, 130, 255);
    let mut canvas = Canvas::new(W, H, grey);
    canvas.draw(&list, ui.text().atlas(), ui.images());
    let frame = UiFrameHandle::new();
    frame.submit_parts(&list, ui.text().atlas(), ui.images());
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    gpu.render_frame(&frame, out, Some(grey)).unwrap();
    let image = device.read_texture_rgba8(out).unwrap();
    let (worst, over) = compare(&image, &canvas, 2);
    eprintln!("shadows and arcs, GPU vs canvas: worst {worst} levels");
    assert_eq!(over, 0, "pixels more than 2 levels off; worst {worst}");
    assert_eq!(gpu.stats().instances as usize, list.len());
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn clips_hide_what_they_should() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let mut list = DrawList::new();
    list.push(DrawCmd::PushClip(Rect::new(10.0, 10.0, 40.0, 30.0)));
    list.push(DrawCmd::PushClip(Rect::new(30.0, 0.0, 60.0, 60.0)));
    list.push(DrawCmd::Rect {
        rect: Rect::new(0.0, 0.0, W as f32, H as f32),
        color: red,
    });
    list.push(DrawCmd::PopClip);
    list.push(DrawCmd::Circle {
        center: (10.0, 10.0),
        radius: 8.0,
        color: Color::WHITE,
        stroke: 0.0,
    });
    list.push(DrawCmd::PopClip);
    list.push(DrawCmd::PopClip); // Unbalanced pops are ignored, as in `Canvas`.
    list.push(DrawCmd::Rect {
        rect: Rect::new(100.0, 80.0, 10.0, 10.0),
        color: red,
    });
    let atlas = euc_ui::GlyphAtlas::default();
    let images = ImageStore::new();
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(&list, &atlas, &images);

    let frame = UiFrameHandle::new();
    frame.submit_parts(&list, &atlas, &images);
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let image = device.read_texture_rgba8(out).unwrap();

    assert_eq!(pixel(&image, 35, 20), [255, 0, 0, 255], "inside both clips");
    assert_eq!(
        pixel(&image, 20, 20),
        [0, 0, 0, 255],
        "outside the inner clip"
    );
    assert_eq!(
        pixel(&image, 55, 20),
        [0, 0, 0, 255],
        "outside the outer clip"
    );
    assert_eq!(
        pixel(&image, 35, 45),
        [0, 0, 0, 255],
        "below the outer clip"
    );
    assert_eq!(
        pixel(&image, 12, 12),
        [255, 255, 255, 255],
        "the outer clip again"
    );
    assert_eq!(pixel(&image, 5, 5), [0, 0, 0, 255], "the disc is clipped");
    assert_eq!(
        pixel(&image, 105, 85),
        [255, 0, 0, 255],
        "after the last pop"
    );
    let (worst, over) = compare(&image, &canvas, 1);
    assert_eq!((worst, over), (0, 0), "clip edges match the canvas exactly");
}

#[test]
fn uploads_happen_once_for_repeated_frames() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut ui = text_tree("Ready");
    let mut images = ImageStore::new();
    let image = checker(&mut images);
    *ui.images_mut() = images;
    let node = ui.find("Text")[0];
    let screen = ui.children(ui.root())[0];
    ui.insert(screen, euc_ui::Image::new(image)).unwrap();
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());

    let frame = UiFrameHandle::new();
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    for _ in 0..3 {
        ui.update(&mut cx, &UiFrameInput::default());
        frame.submit(&ui);
        gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    }
    let pages = ui.text().atlas().pages().len() as u64;
    let s = frame.stats();
    assert_eq!(s.frames, 3);
    assert_eq!(pages, 1);
    assert_eq!(s.page_uploads, pages, "the atlas page once");
    assert_eq!(s.image_uploads, 1, "the image once");
    assert_eq!(
        s.instance_uploads, 1,
        "unchanged frames reuse the instance buffer"
    );

    // New glyphs change the page: it uploads again, once.
    ui.set_prop(
        node,
        "text",
        euc_ui::PropValue::Text(TextSource::Raw("Steady xyz".into())),
    );
    for _ in 0..2 {
        ui.update(&mut cx, &UiFrameInput::default());
        frame.submit(&ui);
        gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    }
    let s = frame.stats();
    assert_eq!(s.page_uploads, 2);
    assert_eq!(s.instance_uploads, 2);
    assert_eq!(s.image_uploads, 1);

    // A replaced image uploads again; the draw list is unchanged.
    assert!(ui.images_mut().set(image, 1, 1, vec![0, 255, 0, 255]));
    frame.submit(&ui);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let s = frame.stats();
    assert_eq!((s.image_uploads, s.page_uploads), (2, 2));
    let rect = ui.layout_rect(ui.find("Image")[0]).unwrap();
    let pixels = device.read_texture_rgba8(out).unwrap();
    let (x, y) = rect.center();
    assert_eq!(pixel(&pixels, x as u32, y as u32), [0, 255, 0, 255]);
}

#[test]
fn a_wrong_target_format_is_an_error() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8UnormSrgb);
    let ui = UiTree::new(UiRootDesc::default());
    assert!(matches!(
        gpu.render(&ui, out, None),
        Err(UiRenderError::FormatMismatch { .. })
    ));
}

fn view() -> View {
    View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, W, H)
}

#[test]
fn the_feature_draws_a_menu_only_frame_in_the_renderer() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
        output_format: Format::Rgba8Unorm,
    };
    let mut r = Renderer::new(&device, desc).unwrap();
    r.remove_feature(SpriteFeature::NAME);
    let feature = UiFeature::new().with_gpu_timing(true);
    let frame = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();

    let text = text_tree("Menu 42");
    let mut images = ImageStore::new();
    let list = scene(&mut images, text.draw_list());
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(&list, text.text().atlas(), &images);

    frame.submit_parts(&list, text.text().atlas(), &images);
    let image = r
        .render_and_capture(&[view()], ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    let (worst, over) = compare(&image, &canvas, 2);
    assert_eq!(over, 0, "worst {worst}");
    assert!(r
        .last_report()
        .passes
        .iter()
        .any(|p| p == &format!("view0/{}", UiFeature::NAME)));

    // A second frame reads the first frame's timestamps when the adapter has them.
    frame.submit_parts(&list, text.text().atlas(), &images);
    r.render(&FrameInput {
        views: &[view()],
        time: 0.0,
    })
    .unwrap();
    r.render(&FrameInput {
        views: &[view()],
        time: 0.0,
    })
    .unwrap();
    let stats = frame.stats();
    assert_eq!(stats.instance_uploads, 1);
    if device.caps().timestamps_in_encoders {
        let ms = stats.gpu_ms.expect("timed");
        eprintln!(
            "UI pass on {}: {ms:.3} ms for {} quads in {} draws at {W}x{H}",
            device.info().name,
            stats.instances,
            stats.draw_calls
        );
    }
    let counters = r.feature_counters(UiFeature::NAME);
    assert!(counters.contains(&("instances", u64::from(stats.instances))));
}

/// Renders every view at half size, as post's upscaler does under `r.post.scale`.
struct HalfScale;

impl euc_renderer::RenderFeature for HalfScale {
    fn name(&self) -> &'static str {
        "test.half_scale"
    }

    fn render_scale(&mut self, _view: &View, _frame: u64) -> Option<f32> {
        Some(0.5)
    }

    fn build(
        &mut self,
        _view: &View,
        _graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
    }
}

#[test]
fn hud_lays_out_at_the_output_size_under_render_scale() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
        output_format: Format::Rgba8Unorm,
    };
    let mut r = Renderer::new(&device, desc).unwrap();
    r.remove_feature(SpriteFeature::NAME);
    r.add_feature(Box::new(HalfScale)).unwrap();
    let feature = UiFeature::new();
    let frame = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();
    let text = text_tree("Menu 42");
    let mut images = ImageStore::new();
    let list = scene(&mut images, text.draw_list());
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(&list, text.text().atlas(), &images);
    frame.submit_parts(&list, text.text().atlas(), &images);
    let captured = r.render_and_capture(&[view()], ViewId(0)).unwrap();
    assert_eq!(
        (captured.width, captured.height),
        (W, H),
        "the output keeps its size"
    );
    let image = captured.to_rgba8().unwrap();
    // The same pixels as at native scale: the UI is never drawn at the render size.
    let (worst, over) = compare(&image, &canvas, 2);
    assert_eq!(over, 0, "worst {worst}");
}

fn srgb(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

#[test]
fn the_feature_draws_over_the_post_processed_frame_in_its_colour_space() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // The deferred path with its sRGB output: tonemapped scene, then the UI.
    let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
    assert!(r.output_format().is_srgb());
    let base = r
        .render_and_capture(&[view()], ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();

    let feature = UiFeature::new();
    let frame = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();
    let mut list = DrawList::new();
    let grey = Color::rgba8(128, 128, 128, 255);
    list.push(DrawCmd::Rect {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        color: grey,
    });
    list.push(DrawCmd::Rect {
        rect: Rect::new(40.0, 10.0, 20.0, 20.0),
        color: Color::rgba(1.0, 1.0, 1.0, 0.5),
    });
    frame.submit_parts(&list, &euc_ui::GlyphAtlas::default(), &ImageStore::new());
    let image = r
        .render_and_capture(&[view()], ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();

    // An opaque UI colour is stored as the UI asked, not tonemapped or linearised twice.
    let p = pixel(&image, 20, 20);
    assert!(p[..3].iter().all(|c| c.abs_diff(128) <= 1), "{p:?}");
    // Outside the UI the post-processed frame is untouched.
    assert_eq!(pixel(&image, 80, 60), pixel(&base, 80, 60));
    // A half-transparent box blends over the frame in linear light, as sRGB targets do.
    let under = pixel(&base, 50, 20);
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let want = (srgb(0.5 + 0.5 * lin(under[0])) * 255.0).round() as u8;
    let got = pixel(&image, 50, 20)[0];
    assert!(got.abs_diff(want) <= 2, "{got} vs {want}");
}

#[test]
fn an_unchanged_layer_keeps_its_instances() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut ui = text_tree("Hp 90");
    let (_, menu) = ui.push_screen(ScreenLayer::Menu);
    ui.set_style(menu, "padding", "40");
    ui.insert(menu, Text::new(TextSource::Raw("Paused".into())))
        .unwrap();
    let mut cx = ReactiveCx::new();
    let frame = UiFrameHandle::new();
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    let mut draw = |ui: &mut UiTree| {
        ui.update(&mut cx, &UiFrameInput::default());
        frame.submit(ui);
        gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
        frame.stats()
    };
    let first = draw(&mut ui);
    assert_eq!(first.layer_rebuilds, [0, 1, 1, 0]);
    let hp = ui.find("Text")[0];
    ui.set_prop(
        hp,
        "text",
        euc_ui::PropValue::Text(TextSource::Raw("Hp 85".into())),
    );
    let s = draw(&mut ui);
    assert_eq!(
        s.layer_rebuilds,
        [0, 2, 1, 0],
        "only the HUD layer is rebuilt"
    );
    assert_eq!(s.instances, first.instances);

    // Both layers still draw, and match the canvas.
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let pixels = device.read_texture_rgba8(out).unwrap();
    let (worst, over) = compare(&pixels, &canvas, 2);
    assert_eq!(over, 0, "worst {worst}");
}

#[test]
fn new_glyphs_upload_only_the_changed_box() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut ui = text_tree("Ready");
    let mut cx = ReactiveCx::new();
    let frame = UiFrameHandle::new();
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    frame.submit(&ui);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let page = u64::from(euc_ui::ATLAS_PAGE) * u64::from(euc_ui::ATLAS_PAGE);
    assert_eq!(
        frame.stats().page_upload_bytes,
        page,
        "a new page goes whole"
    );

    let node = ui.find("Text")[0];
    ui.set_prop(
        node,
        "text",
        euc_ui::PropValue::Text(TextSource::Raw("Ready xyz".into())),
    );
    ui.update(&mut cx, &UiFrameInput::default());
    frame.submit(&ui);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let s = frame.stats();
    let sent = s.page_upload_bytes - page;
    assert_eq!(s.page_uploads, 2);
    assert!(sent > 0 && sent * 100 < page, "{sent} bytes of {page}");

    // The new glyphs are on the GPU: the frame matches the canvas.
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    let pixels = device.read_texture_rgba8(out).unwrap();
    let (worst, over) = compare(&pixels, &canvas, 2);
    assert_eq!(over, 0, "worst {worst}");
}

#[test]
fn the_renderer_reports_paper_white_on_a_float_output_only() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let make = |output_format| {
        Renderer::new(
            &device,
            RendererDesc {
                settings: RendererSettings {
                    pipeline: PipelineKind::Forward2d,
                    ..RendererSettings::default()
                },
                output_format,
            },
        )
        .unwrap()
    };
    assert_eq!(make(Format::Rgba8Unorm).paper_white_nits(), None);
    let mut hdr = make(Format::Rgba16Float);
    assert_eq!(hdr.paper_white_nits(), Some(200.0));
    let used = hdr.apply_settings(&|k: &str| {
        (k == "r.post.paper_white").then_some(euc_reflect::settings::SettingValue::Float(300.0))
    });
    assert!(used.iter().any(|k| k == "r.post.paper_white"));
    assert_eq!(hdr.paper_white_nits(), Some(300.0));
    // The UI feature draws into the float output with it.
    hdr.remove_feature(SpriteFeature::NAME);
    hdr.add_feature(Box::new(UiFeature::new())).unwrap();
    hdr.render(&FrameInput {
        views: &[view()],
        time: 0.0,
    })
    .unwrap();
}

/// UI-46's shapes: gradients, polygons, rounded clips (one inside another) and an image drawn
/// far under its own size from its smaller copies.
#[test]
fn gradients_polygons_rounded_clips_and_mips_match_the_canvas() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut images = ImageStore::new();
    let rgba: Vec<u8> = (0..64 * 64u32)
        .flat_map(|i| {
            let (x, y) = (i % 64, i / 64);
            // One-pixel stripes: grey when averaged, one colour or the other when not.
            [
                if (x + y) % 2 == 0 { 255 } else { 0 },
                (y * 4) as u8,
                80,
                255,
            ]
        })
        .collect();
    let stripes = images.add_mipped(64, 64, rgba).unwrap();
    let (red, blue) = (
        Color::rgba8(220, 40, 30, 255),
        Color::rgba8(20, 60, 230, 160),
    );
    let mut list = DrawList::new();
    list.gradient(Rect::new(4.0, 4.0, 40.0, 24.0), red, blue, (0.0, 1.0));
    list.push(DrawCmd::Gradient {
        rect: Rect::new(48.5, 4.25, 36.0, 24.0),
        radius: 8.0,
        from: blue,
        to: red,
        direction: (1.0, 1.0),
    });
    list.polygon(&[(92.0, 6.0), (122.5, 14.0), (98.0, 30.0)], red);
    // An arrow head, which is not convex.
    list.polygon(
        &[(6.0, 36.0), (30.0, 46.0), (6.0, 56.0), (13.0, 46.0)],
        Color::rgba8(255, 255, 255, 200),
    );
    list.push_clip(Rect::new(40.0, 34.0, 44.0, 30.0), 12.0);
    list.push(DrawCmd::Rect {
        rect: Rect::new(30.0, 30.0, 80.0, 50.0),
        color: blue,
    });
    list.push_clip(Rect::new(60.0, 40.0, 50.0, 40.0), 9.0);
    list.push(DrawCmd::Rect {
        rect: Rect::new(30.0, 30.0, 80.0, 50.0),
        color: red,
    });
    list.pop_clip();
    list.pop_clip();
    let image = |rect| DrawCmd::Image {
        rect,
        image: stripes,
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        tint: Color::WHITE,
    };
    list.push(image(Rect::new(92.0, 36.0, 10.0, 10.0)));
    list.push(image(Rect::new(4.0, 66.0, 25.0, 25.0)));

    let text = text_tree("Ag");
    let mut canvas = Canvas::new(W, H, Color::BLACK);
    canvas.draw(&list, text.text().atlas(), &images);
    let frame = UiFrameHandle::new();
    frame.submit_parts(&list, text.text().atlas(), &images);
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let out = target(&device, Format::Rgba8Unorm);
    gpu.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    let pixels = device.read_texture_rgba8(out).unwrap();
    let (worst, over) = compare(&pixels, &canvas, 3);
    assert_eq!(over, 0, "worst {worst}");

    // The clip's corner is cut, its middle is not, and the inner clip is cut by both.
    assert_eq!(pixel(&pixels, 41, 35), [0, 0, 0, 255]);
    assert!(pixel(&pixels, 50, 50)[2] > 100);
    assert!(pixel(&pixels, 72, 52)[0] > 200);
    assert_eq!(pixel(&pixels, 82, 62), [0, 0, 0, 255]);
    // Inside the arrow head's notch there is nothing.
    assert_eq!(pixel(&pixels, 8, 46), [0, 0, 0, 255]);
    // The stripes shrank to their average, not to one or the other. Half the light of 255 is 188.
    let r = pixel(&pixels, 97, 41)[0];
    assert!((180..=196).contains(&r), "{r}");
    assert!(device.take_validation_errors().is_empty());
}
