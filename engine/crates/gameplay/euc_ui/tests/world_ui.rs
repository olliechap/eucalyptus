//! UI-06: the rotating round minimap, nameplates decluttered by their measured size, and the
//! world layer drawn after the 3D scene with a one-tap depth test.

use std::path::Path;

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    FrameInput, PipelineKind, Renderer, RendererDesc, RendererSettings, View, ViewId,
};
use euc_rhi::{
    ColorAttachment, DepthAttachment, Device, Format, RenderPassDesc, TextureDesc, TextureUsage,
};
use euc_ui::*;

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn tree(w: f32, h: f32, layer: ScreenLayer) -> (UiTree, UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: w,
        height: h,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    let (_, screen) = ui.push_screen(layer);
    ui.set_style(screen, "align-items", "start");
    ui.set_style(screen, "padding", "0");
    (ui, screen)
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx) {
    ui.update(cx, &UiFrameInput::default());
}

fn canvas(ui: &UiTree, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, Color::BLACK);
    c.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    c
}

const YELLOW: [u8; 4] = [255, 255, 0, 255];
const GREY: [u8; 4] = [64, 64, 64, 255];

/// A 16×16 map, 10 m a texel: grey, with a 2×2 yellow patch at texels 12..14, 3..5, which is
/// world (120..140, 30..50).
fn map(ui: &mut UiTree) -> ImageId {
    let mut rgba = Vec::new();
    for y in 0..16 {
        for x in 0..16 {
            let patch = (12..14).contains(&x) && (3..5).contains(&y);
            rgba.extend(if patch { YELLOW } else { GREY });
        }
    }
    ui.images_mut().add(16, 16, rgba).unwrap()
}

const FRAME: MapFrame = MapFrame {
    origin: (0.0, 0.0),
    size_m: (160.0, 160.0),
};

/// A rotating round 100×100 minimap at (10, 10) around (80, 80), 80 m to the rim.
fn minimap(ui: &mut UiTree, screen: UiNodeId) -> UiNodeId {
    ui.add_style_sheet(
        "Minimap { width: 100; height: 100; padding: 0; margin: 10; background: #000000; border-width: 0; color: #ffffff; accent-color: #00ff00; }",
    )
    .unwrap();
    let image = map(ui);
    ui.insert(screen, Minimap::new(Some(image), FRAME).rotating().round())
        .unwrap()
}

fn view(heading: f32, markers: Vec<MapMarker>) -> PropValue {
    PropValue::Hud(HudData::Map(MapView {
        player: (80.0, 80.0),
        heading,
        range_m: 80.0,
        markers,
    }))
}

fn patch_marker() -> MapMarker {
    MapMarker {
        x: 130.0,
        z: 40.0,
        shape: MarkerShape::Dot,
        color: None,
        clamp: false,
    }
}

#[test]
fn rotated_minimap_keeps_markers_aligned() {
    let (mut ui, screen) = tree(120.0, 120.0, ScreenLayer::Hud);
    let node = minimap(&mut ui, screen);
    let mut cx = ReactiveCx::new();
    let area = {
        frame(&mut ui, &mut cx);
        ui.layout_rect(node).unwrap()
    };
    assert_eq!(area, Rect::new(10.0, 10.0, 100.0, 100.0));
    let mut seen = Vec::new();
    for heading in [0.0, 37.0, 90.0, 200.0] {
        // The map alone: the patch is where the marker would go.
        ui.set_prop(node, "view", view(heading, Vec::new()));
        frame(&mut ui, &mut cx);
        let map = ui.widget_as::<Minimap>(node).unwrap();
        let ((x, y), clamped) = map.place(area, 130.0, 40.0, false, 0.0).unwrap();
        assert!(!clamped);
        let c = canvas(&ui, 120, 120);
        assert_eq!(c.pixel(x as u32, y as u32), YELLOW, "heading {heading}");
        seen.push((x.round(), y.round()));

        // With the marker: its dot sits on that spot.
        ui.set_prop(node, "view", view(heading, vec![patch_marker()]));
        frame(&mut ui, &mut cx);
        let dot = ui.draw_list().cmds.iter().find_map(|c| match c {
            DrawCmd::Circle { center, color, .. } if color.g > 0.9 && color.r < 0.1 => {
                Some(*center)
            }
            _ => None,
        });
        let dot = dot.expect("the marker's dot");
        assert!((dot.0 - x).abs() < 1e-3 && (dot.1 - y).abs() < 1e-3);
    }
    // The patch is north-east of the player: up and right north-up, and to the left when the
    // player faces east.
    assert!(seen[0].0 > 60.0 && seen[0].1 < 60.0, "{:?}", seen[0]);
    assert!(seen[2].0 < 60.0 && seen[2].1 < 60.0, "{:?}", seen[2]);
    assert!(seen.windows(2).all(|w| w[0] != w[1]), "it turns: {seen:?}");

    // Round: the corners outside the disc stay clear, the inside shows the map.
    let c = canvas(&ui, 120, 120);
    assert_eq!(c.pixel(12, 12), [0, 0, 0, 255]);
    assert_eq!(c.pixel(60, 90), GREY);

    // Clamped markers stop at the rim, not the box's corner.
    let map = ui.widget_as::<Minimap>(node).unwrap();
    let ((x, y), clamped) = map.place(area, 400.0, -400.0, true, 4.0).unwrap();
    let r = ((x - 60.0).powi(2) + (y - 60.0).powi(2)).sqrt();
    assert!(clamped && (r - 46.0).abs() < 1e-3, "{r}");
    assert!(map.place(area, 400.0, -400.0, false, 4.0).is_none());
}

/// A pinhole camera at the origin looking down +z: x right, y down, 100 px focal length on a
/// 200 by 200 screen.
fn project(p: WorldPos) -> Option<Projected> {
    let v = p.0;
    let depth = v.z as f32;
    let d = if depth.abs() < 1e-3 { 1e-3 } else { depth };
    Some(Projected {
        x: 100.0 + 100.0 * v.x as f32 / d,
        y: 100.0 + 100.0 * v.y as f32 / d,
        depth,
    })
}

fn plate(x: f64, z: f64, name: &str) -> WorldMarker {
    WorldMarker {
        pos: WorldPos(DVec3 { x, y: 0.0, z }),
        kind: WorldMarkerKind::Nameplate,
        label: TextSource::Raw(name.into()),
        color: None,
        health: None,
    }
}

#[test]
fn nameplates_declutter_by_their_measured_size() {
    let (mut ui, screen) = tree(200.0, 200.0, ScreenLayer::World);
    let node = ui.insert(screen, WorldMarkers::default()).unwrap();
    frame(&mut ui, &mut cx_new());
    let desc = ProjectionDesc::new(Rect::new(0.0, 0.0, 200.0, 200.0), WorldPos::ORIGIN);
    // 30 px apart: closer than the fixed 120 px box, wider than two short labels.
    let markers = [plate(-1.5, 10.0, "A"), plate(1.5, 10.1, "B")];
    let fixed = project_markers(&markers, &desc, project);
    assert!(
        fixed[1].y < fixed[0].y,
        "the fixed box moves the second plate up"
    );

    let measured = project_markers_measured(&markers, &desc, project, |m| {
        nameplate_size(&mut ui, node, m)
    });
    assert_eq!(
        measured[0].y, measured[1].y,
        "measured, they fit side by side"
    );
    let (w, h) = nameplate_size(&mut ui, node, &measured[0]);
    assert!(w > 2.0 && w < 30.0 && h > 8.0, "{w} by {h}");

    // Wide labels still move apart, and still respect the cap.
    let wide = [
        plate(-1.5, 10.0, "A long name"),
        plate(1.5, 10.1, "Another long name"),
    ];
    let out = project_markers_measured(&wide, &desc, project, |m| nameplate_size(&mut ui, node, m));
    assert!(out[1].y < out[0].y);
    let one = ProjectionDesc {
        max_nameplates: 1,
        ..desc
    };
    assert_eq!(
        project_markers_measured(&wide, &one, project, |m| nameplate_size(&mut ui, node, m)).len(),
        1,
        "ui.nameplates.max still caps the count"
    );

    // Each nameplate stands for its projected point; the widget marks its run with it.
    let o = measured[0]
        .occluder
        .expect("nameplates carry their world point");
    assert_eq!(o.anchor, (85.0, 100.0));
    assert!((o.depth - 10.0).abs() < 1e-4);
    ui.set_prop(
        node,
        "markers",
        PropValue::Hud(HudData::Markers(measured.clone())),
    );
    frame(&mut ui, &mut cx_new());
    let (world, _) = ui.layer_list(ScreenLayer::World);
    let runs = world
        .cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Occlude(Some(_))))
        .count();
    assert_eq!(runs, 2);
    assert!(ui.layer_list(ScreenLayer::Hud).0.is_empty());
}

fn cx_new() -> ReactiveCx {
    ReactiveCx::new()
}

const W: u32 = 200;
const H: u32 = 200;

/// Two nameplates: "Near" in front of a wall at 0.2 m, "Far" behind it.
fn plates_tree() -> UiTree {
    let (mut ui, screen) = tree(W as f32, H as f32, ScreenLayer::World);
    ui.add_style_sheet("WorldMarkers { font-size: 16; color: #ffffff; }")
        .unwrap();
    let node = ui.insert(screen, WorldMarkers::default()).unwrap();
    let marker = |x: f32, depth: f32, name: &str| ScreenMarker {
        kind: WorldMarkerKind::Nameplate,
        x,
        y: 100.0,
        distance: depth,
        label: TextSource::Raw(name.into()),
        color: None,
        health: None,
        alpha: 1.0,
        offscreen: false,
        angle: 0.0,
        occluder: Some(Occluder {
            anchor: (x, 100.0),
            depth,
        }),
    };
    ui.set_prop(
        node,
        "markers",
        PropValue::Hud(HudData::Markers(vec![
            marker(50.0, 0.1, "Near"),
            marker(150.0, 10.0, "Far"),
        ])),
    );
    frame(&mut ui, &mut cx_new());
    ui
}

/// Lit pixels left and right of the middle.
fn lit_halves(pixels: &[u8]) -> (usize, usize) {
    let mut out = (0, 0);
    for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[0] > 64 {
            if (i as u32 % W) < W / 2 {
                out.0 += 1;
            } else {
                out.1 += 1;
            }
        }
    }
    out
}

#[test]
fn nameplates_behind_the_scene_are_hidden_by_one_depth_tap() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let ui = plates_tree();
    let color = device
        .create_texture(&TextureDesc::d2(
            "test.world.color",
            W,
            H,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    // The scene: a wall at reverse-Z depth 0.5, which is 0.2 m with a 0.1 m near plane.
    let depth = device
        .create_texture(&TextureDesc::d2(
            "test.world.depth",
            W / 2,
            H / 2,
            Format::Depth32Float,
            TextureUsage::DEPTH_STENCIL | TextureUsage::SAMPLED,
        ))
        .unwrap();
    device.submit_with("test.depth", |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "test.depth".into(),
            depth: Some(DepthAttachment::clear(depth, 0.5)),
            ..RenderPassDesc::default()
        });
        encoder.end_render_pass();
    });

    let frame = UiFrameHandle::new();
    frame.submit(&ui);
    let mut gpu = UiRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    gpu.sync(&frame).unwrap();
    assert!(!gpu.layer_is_empty(ScreenLayer::World));
    // An infinite reverse-Z projection with a 0.1 m near plane.
    let projection = [0.0, 0.1, -1.0, 0.0];
    let mut draw_with = |occluded: bool| {
        let draw = gpu
            .draw_layers(W, H, &[ScreenLayer::World], Some(projection))
            .unwrap();
        device.submit_with("test.world", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "test.world".into(),
                color: vec![ColorAttachment::clear(color, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            if occluded {
                draw.record_occluded(encoder, depth);
            } else {
                draw.record(encoder);
            }
            encoder.end_render_pass();
        });
        assert!(device.take_validation_errors().is_empty());
        lit_halves(&device.read_texture_rgba8(color).unwrap())
    };
    let (near, far) = draw_with(false);
    assert!(
        near > 20 && far > 20,
        "both drawn without the test: {near}, {far}"
    );
    let (near_tested, far_tested) = draw_with(true);
    assert_eq!(near_tested, near, "in front of the wall: drawn whole");
    assert_eq!(far_tested, 0, "behind the wall: hidden");
}

#[test]
fn the_feature_draws_the_world_layer_after_post() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Deferred,
            ..RendererSettings::default()
        },
        output_format: Format::Rgba8Unorm,
    };
    let mut r = Renderer::new(&device, desc).unwrap();
    let feature = UiFeature::new();
    let handle = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();
    handle.submit(&plates_tree());
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, W, H);
    // The first frame syncs; the second builds the world pass.
    for _ in 0..2 {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .unwrap();
    }
    let passes = &r.last_report().passes;
    let at = |name: &str| passes.iter().position(|p| p == &format!("view0/{name}"));
    let world = at(UiFeature::WORLD_PASS).expect("the world pass");
    assert!(at(UiFeature::NAME).is_none_or(|ui| ui > world));
    assert!(device.take_validation_errors().is_empty());
}
