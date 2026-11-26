//! GPU test of the pixel canvas on whatever adapter is present (lavapipe in CI). Returns early
//! when there is no adapter.

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    cycle_palette, light_at, Canvas2d, Canvas2dFeature, CanvasBlend, CanvasFrame, CanvasGrade,
    CanvasLight, CanvasLighting, CanvasQuad, InkLayer, InstanceDesc, MaterialParams, MeshData,
    PipelineKind, Renderer, RendererDesc, RendererSettings, SpriteFeature, View, ViewId,
    PALETTE_ENTRIES,
};
use euc_rhi::{Device, Format};

#[test]
fn the_canvas_draws_pixel_art_scaled_by_whole_pixels_with_borders() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    // The canvas replaces the sprite feature on forward2d.
    assert!(!r.features().iter().any(|(n, _)| *n == SpriteFeature::NAME));
    // A 2x1 texture: red, then half-transparent white.
    let tex = canvas
        .add_texture(2, 1, vec![255, 0, 0, 255, 255, 255, 255, 0])
        .unwrap();
    // A 4x2 canvas in a 12x6 output: 3x, no border across, centred.
    let mut frame = CanvasFrame::new(4, 2);
    frame.clear = [0.0, 0.0, 1.0, 1.0];
    frame.border = [0.0, 1.0, 0.0, 1.0];
    frame.push(CanvasQuad::new(tex, [0, 0, 2, 1], [1, 1]));
    canvas.submit(frame);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 14, 6);
    let image = r
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .expect("frame")
        .to_rgba8()
        .expect("rgba8");
    let px = |x: u32, y: u32| {
        let i = ((y * 14 + x) * 4) as usize;
        [image[i], image[i + 1], image[i + 2]]
    };
    // 14 wide: 3x scale is 12 wide, one column of border each side.
    assert_eq!(px(0, 0), [0, 255, 0], "border");
    assert_eq!(px(1, 0), [0, 0, 255], "canvas background");
    // Canvas pixel (1, 1) is red: output x 1 + 3..1 + 6, y 3..6.
    assert_eq!(px(4, 3), [255, 0, 0]);
    assert_eq!(px(6, 5), [255, 0, 0]);
    // Canvas pixel (2, 1) is the transparent texel: the background shows.
    assert_eq!(px(7, 4), [0, 0, 255]);
    assert_eq!(px(13, 5), [0, 255, 0], "border");
}

fn renderer_2d(device: &Device) -> Renderer {
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    Renderer::new(device, desc).expect("renderer")
}

fn capture(r: &mut Renderer, view: &View) -> Vec<u8> {
    r.render_and_capture(std::slice::from_ref(view), ViewId(0))
        .expect("frame")
        .to_rgba8()
        .expect("rgba8")
}

#[test]
fn canvas_draws_at_its_own_resolution() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = renderer_2d(&device);
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    // A one-pixel line 12 pixels long, turned an eighth of a turn: a diagonal on a 16x16
    // canvas, drawn at 4x in a 64x64 output.
    let mut frame = CanvasFrame::new(16, 16);
    frame.push(
        CanvasQuad::new(white, [0, 0, 1, 1], [2, 7])
            .sized([12, 1])
            .rotated(std::f32::consts::FRAC_PI_4),
    );
    canvas.submit(frame);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 64);
    let image = capture(&mut r, &view);
    let px = |x: u32, y: u32| {
        let i = ((y * 64 + x) * 4) as usize;
        [image[i], image[i + 1], image[i + 2], image[i + 3]]
    };
    // Every 4x4 block of the output is one canvas pixel: a rotated edge cannot cut a block.
    let mut lit = 0;
    for by in 0..16 {
        for bx in 0..16 {
            let first = px(bx * 4, by * 4);
            for y in 0..4 {
                for x in 0..4 {
                    assert_eq!(px(bx * 4 + x, by * 4 + y), first, "block ({bx}, {by})");
                }
            }
            lit += (first[0] == 255) as u32;
        }
    }
    // The line covers some canvas pixels and runs down and to the right (clockwise from +x).
    assert!(lit >= 6, "{lit} canvas pixels lit");
    assert_eq!(px(8 * 4, 8 * 4)[0], 255, "the centre of the line");
    assert_eq!(px(12 * 4, 4 * 4)[0], 0, "up and right stays dark");
}

/// sRGB byte to linear.
fn linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear to an sRGB byte.
fn srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// A red cube in a 3D world with the canvas over it, and a 64x48 view of it with the cube under
/// the centre.
fn world_with_canvas(device: &Device) -> (Renderer, Canvas2d, View) {
    let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
    let feature = Canvas2dFeature::over_world();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams {
        base_color: [0.8, 0.2, 0.2, 1.0],
        ..MaterialParams::default()
    });
    let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
    desc.material = material;
    scene.spawn(desc).unwrap();
    let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, 0.0, 1.4)), 1.2, 64, 48)
        .looking_at(WorldPos::ORIGIN);
    (r, canvas, view)
}

#[test]
fn overlay_composites_premultiplied() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = world_with_canvas(&device);
    // A half-transparent green texel, at 4x over the 64x48 output.
    let green = canvas.add_texture(1, 1, vec![0, 255, 0, 128]).unwrap();
    canvas.submit(CanvasFrame::new(16, 12).over_world());
    let world = capture(&mut r, &view);
    let mut frame = CanvasFrame::new(16, 12).over_world();
    frame.push(CanvasQuad::new(green, [0, 0, 1, 1], [4, 3]).sized([8, 6]));
    canvas.submit(frame);
    let over = capture(&mut r, &view);
    let at = |img: &[u8], x: u32, y: u32| {
        let i = ((y * 64 + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2]]
    };
    // The quad's pixels match a straight-alpha draw straight onto the world, as the canvas
    // drew before it had its own target; outside it the world is untouched.
    let a = 128.0 / 255.0;
    for (x, y) in [(32, 24), (20, 16), (44, 30)] {
        let dst = at(&world, x, y);
        let expected = [0u8, 255, 0]
            .map(linear)
            .iter()
            .zip(dst.map(linear))
            .map(|(s, d)| srgb(s * a + d * (1.0 - a)))
            .collect::<Vec<_>>();
        let got = at(&over, x, y);
        for k in 0..3 {
            assert!(
                got[k].abs_diff(expected[k]) <= 1,
                "({x}, {y}) channel {k}: {got:?} vs {expected:?} over {dst:?}"
            );
        }
    }
    assert_eq!(at(&over, 2, 2), at(&world, 2, 2));
    assert_eq!(at(&over, 60, 44), at(&world, 60, 44));
    // The cube is under the centre, so the test blends over a colour, not black.
    assert!(at(&world, 32, 24)[0] > 40);
}

/// A 2D renderer with the canvas, and a view of `w` by `h`.
fn canvas_2d(device: &Device, w: u32, h: u32) -> (Renderer, Canvas2d, View) {
    let mut r = renderer_2d(device);
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    (
        r,
        canvas,
        View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, w, h),
    )
}

/// The RGB of pixel `(x, y)` in an RGBA8 image `w` wide.
fn rgb(image: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2]]
}

fn assert_near(got: [u8; 3], want: [u8; 3], what: &str) {
    for k in 0..3 {
        assert!(got[k].abs_diff(want[k]) <= 1, "{what}: {got:?} vs {want:?}");
    }
}

/// A linear grey as sRGB bytes.
fn grey(linear: f32) -> [u8; 3] {
    [srgb(linear); 3]
}

#[test]
fn additive_quad_brightens_and_multiply_darkens() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mut frame = CanvasFrame::new(4, 1);
    frame.clear = [0.25, 0.25, 0.25, 1.0];
    let quad = |x| CanvasQuad::new(white, [0, 0, 1, 1], [x, 0]);
    frame.push(
        quad(0)
            .blended(CanvasBlend::Additive)
            .tinted([0.5, 0.5, 0.5, 1.0]),
    );
    frame.push(
        quad(1)
            .blended(CanvasBlend::Multiply)
            .tinted([0.5, 0.5, 0.5, 1.0]),
    );
    // Half-transparent black multiplies by mix(1, 0, 0.5) = 0.5.
    frame.push(
        quad(2)
            .blended(CanvasBlend::Multiply)
            .tinted([0.0, 0.0, 0.0, 0.5]),
    );
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_near(rgb(&image, 4, 0, 0), grey(0.75), "additive");
    assert_near(rgb(&image, 4, 1, 0), grey(0.125), "multiply");
    assert_near(
        rgb(&image, 4, 2, 0),
        grey(0.125),
        "half-transparent multiply",
    );
    assert_near(rgb(&image, 4, 3, 0), grey(0.25), "background");
}

#[test]
fn overlay_additive_adds_and_multiply_keeps_the_world() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = world_with_canvas(&device);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    canvas.submit(CanvasFrame::new(16, 12).over_world());
    let world = capture(&mut r, &view);
    let mut frame = CanvasFrame::new(16, 12).over_world();
    // At 4x: an additive quad over the left half of the centre, a multiply quad over the right.
    frame.push(
        CanvasQuad::new(white, [0, 0, 1, 1], [4, 3])
            .sized([4, 6])
            .blended(CanvasBlend::Additive)
            .tinted([0.0, 0.0, 0.5, 1.0]),
    );
    frame.push(
        CanvasQuad::new(white, [0, 0, 1, 1], [8, 3])
            .sized([4, 6])
            .blended(CanvasBlend::Multiply)
            .tinted([0.0, 0.0, 0.0, 1.0]),
    );
    canvas.submit(frame);
    let over = capture(&mut r, &view);
    // Additive: the world plus linear 0.5 blue.
    let (x, y) = (24, 24);
    let dst = rgb(&world, 64, x, y);
    let want = [dst[0], dst[1], srgb(linear(dst[2]) + 0.5)];
    assert_near(rgb(&over, 64, x, y), want, "additive over the world");
    // Multiply: the canvas drew nothing under it, so the world is unchanged.
    assert_eq!(rgb(&over, 64, 40, 24), rgb(&world, 64, 40, 24));
}

#[test]
fn overlapping_ink_stamps_darken_once() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 32, 16);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    // Two opaque 8x8 squares overlapping by half in one ink layer, and the same two as plain
    // half-transparent quads beside them.
    let mut frame = CanvasFrame::new(32, 16);
    frame.clear = [1.0; 4];
    let square = |x, y| CanvasQuad::new(white, [0, 0, 1, 1], [x, y]).sized([8, 8]);
    let ink = frame.ink([0.0, 0.0, 0.0, 0.5]);
    ink.stamp(square(0, 0));
    ink.stamp(square(4, 4));
    frame.push(square(16, 0).tinted([0.0, 0.0, 0.0, 0.5]));
    frame.push(square(20, 4).tinted([0.0, 0.0, 0.0, 0.5]));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    let once = rgb(&image, 32, 1, 1);
    assert_near(once, grey(0.5), "one stamp");
    assert_eq!(rgb(&image, 32, 6, 6), once, "the overlap darkens once");
    assert_eq!(rgb(&image, 32, 10, 10), once, "the second stamp");
    // Plain quads darken twice where they overlap.
    assert_near(rgb(&image, 32, 22, 6), grey(0.25), "plain overlap");
    assert_near(rgb(&image, 32, 30, 15), grey(1.0), "background");
}

/// Partial coverage max-composites: a half stamp over a half stamp stays half, and a half stamp
/// over a full one stays full. Additive coverage, no blend, or ignoring the tint's alpha all fail.
#[test]
fn partial_ink_coverage_takes_the_max() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 32, 8);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mut frame = CanvasFrame::new(32, 8);
    frame.clear = [1.0; 4];
    let square = |x| CanvasQuad::new(white, [0, 0, 1, 1], [x, 0]).sized([8, 8]);
    let half = [1.0, 1.0, 1.0, 0.5];
    let a = frame.ink([0.0, 0.0, 0.0, 1.0]);
    a.stamp(square(0).tinted(half));
    a.stamp(square(4).tinted(half));
    let b = frame.ink([0.0, 0.0, 0.0, 1.0]);
    b.stamp(square(16));
    b.stamp(square(20).tinted(half));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_near(rgb(&image, 32, 2, 2), grey(0.5), "half");
    assert_near(rgb(&image, 32, 6, 2), grey(0.5), "half over half");
    assert_near(rgb(&image, 32, 22, 2), grey(0.0), "half over full");
    assert_near(rgb(&image, 32, 26, 2), grey(0.5), "half alone");
}

#[test]
fn ink_layer_draws_at_its_index() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 2, 1);
    let red = canvas.add_texture(1, 1, vec![255, 0, 0, 255]).unwrap();
    let mut frame = CanvasFrame::new(2, 1);
    frame.clear = [1.0; 4];
    frame.push(CanvasQuad::new(red, [0, 0, 1, 1], [0, 0]));
    let mut layer = InkLayer::new([0.0, 0.0, 0.0, 0.5], 1);
    layer.stamp(CanvasQuad::new(red, [0, 0, 1, 1], [0, 0]).sized([2, 1]));
    frame.inks.push(layer);
    frame.push(CanvasQuad::new(red, [0, 0, 1, 1], [1, 0]));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    // The quad before the index is shaded; the one after it covers the ink.
    assert_near(rgb(&image, 2, 0, 0), [srgb(0.5), 0, 0], "shaded");
    assert_eq!(rgb(&image, 2, 1, 0), [255, 0, 0], "on top");
}

#[test]
fn grade_skips_the_hud() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 2, 1);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mut frame = CanvasFrame::new(2, 1);
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [0, 0]));
    frame.begin_hud();
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [1, 0]));
    frame.grade = Some(CanvasGrade {
        multiply: [0.5, 0.5, 0.25],
        add: [0.0, 0.25, 0.0],
    });
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_near(
        rgb(&image, 2, 0, 0),
        [srgb(0.5), srgb(0.75), srgb(0.25)],
        "graded",
    );
    assert_eq!(rgb(&image, 2, 1, 0), [255; 3], "the HUD is not graded");
}

#[test]
fn overlay_grade_skips_add() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = world_with_canvas(&device);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    canvas.submit(CanvasFrame::new(16, 12).over_world());
    let world = capture(&mut r, &view);
    let mut frame = CanvasFrame::new(16, 12).over_world();
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [4, 3]).sized([8, 6]));
    frame.grade = Some(CanvasGrade {
        multiply: [0.5; 3],
        add: [0.5; 3],
    });
    canvas.submit(frame);
    let over = capture(&mut r, &view);
    // The canvas's white quad is multiplied; the add is skipped, so the world elsewhere is
    // untouched.
    assert_near(rgb(&over, 64, 32, 24), grey(0.5), "graded quad");
    assert_eq!(rgb(&over, 64, 2, 2), rgb(&world, 64, 2, 2));
    assert_eq!(rgb(&over, 64, 60, 44), rgb(&world, 64, 60, 44));
}

#[test]
fn translucent_background_blends_over_the_border() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = renderer_2d(&device);
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    let mut frame = CanvasFrame::new(2, 2);
    frame.border = [0.0, 0.0, 1.0, 1.0];
    frame.clear = [1.0, 0.0, 0.0, 0.5];
    canvas.submit(frame);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 2, 2);
    let image = capture(&mut r, &view);
    // A full frame's target starts from the border, so the background blends over it.
    let i = (3 * 4) as usize;
    let got = [image[i], image[i + 1], image[i + 2]];
    let want = [srgb(0.5), 0, srgb(0.5)];
    for k in 0..3 {
        assert!(got[k].abs_diff(want[k]) <= 1, "{got:?} vs {want:?}");
    }
}

#[test]
fn lit_canvas_matches_light_at() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 32, 32);
    let mut warm = CanvasLight::new([8.3, 9.7], 10.0, [0.9, 0.6, 0.2]);
    warm.falloff = 1.0;
    let smooth = CanvasLighting {
        ambient: [0.2; 3],
        lights: vec![warm, CanvasLight::new([22.0, 20.5], 12.0, [0.1, 0.3, 0.8])],
    };
    let mut banded_light = CanvasLight::new([16.0, 16.0], 14.0, [0.8; 3]);
    banded_light.bands = 4;
    banded_light.falloff = 1.0;
    let banded = CanvasLighting {
        ambient: [0.1; 3],
        lights: vec![banded_light],
    };
    for (lighting, exact_bands) in [(smooth, false), (banded, true)] {
        let mut frame = CanvasFrame::new(32, 32);
        frame.clear = [1.0; 4];
        frame.lighting = Some(lighting.clone());
        canvas.submit(frame);
        let image = capture(&mut r, &view);
        for y in 0..32 {
            for x in 0..32 {
                if exact_bands {
                    // Away from band edges only: the GPU and the CPU may round an edge apart.
                    let light = lighting.lights[0];
                    let [cx, cy] = [light.at[0].floor() + 0.5, light.at[1].floor() + 0.5];
                    let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt()
                        / light.radius;
                    let tb = (1.0 - d).clamp(0.0, 1.0) * light.bands as f32;
                    if (tb - tb.round()).abs() <= 1e-3 {
                        continue;
                    }
                }
                let want = light_at(&lighting, [x, y]).map(srgb);
                let got = rgb(&image, 32, x, y);
                for k in 0..3 {
                    assert!(
                        got[k].abs_diff(want[k]) <= 2,
                        "({x}, {y}): {got:?} vs {want:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn no_lighting_adds_no_pass() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 8, 8);
    canvas.submit(CanvasFrame::new(8, 8));
    capture(&mut r, &view);
    assert!(!r.graph_json().unwrap().contains(Canvas2dFeature::LIGHT));
    let mut lit = CanvasFrame::new(8, 8);
    lit.lighting = Some(CanvasLighting {
        ambient: [1.0; 3],
        lights: Vec::new(),
    });
    canvas.submit(lit);
    capture(&mut r, &view);
    assert!(r.graph_json().unwrap().contains(Canvas2dFeature::LIGHT));
}

#[test]
fn emissive_mask_lights_its_pixels() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    let sprite = canvas
        .add_texture(2, 1, vec![255, 128, 0, 255, 255, 128, 0, 255])
        .unwrap();
    // The mask lights the left texel fully and leaves the right one dark.
    let mask = canvas
        .add_texture(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 0])
        .unwrap();
    let mut frame = CanvasFrame::new(4, 1);
    frame.clear = [1.0; 4];
    frame.push(CanvasQuad::new(sprite, [0, 0, 2, 1], [0, 0]).with_emissive(mask));
    frame.lighting = Some(CanvasLighting {
        ambient: [0.1; 3],
        lights: Vec::new(),
    });
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 4, 0, 0), [255, 128, 0], "masked: full colour");
    let dark = [srgb(0.1 * linear(255)), srgb(0.1 * linear(128)), 0];
    assert_near(rgb(&image, 4, 1, 0), dark, "unmasked: darkened");
    assert_near(rgb(&image, 4, 2, 0), grey(0.1), "background: darkened");
}

#[test]
fn hud_draws_unlit() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 2, 1);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mut frame = CanvasFrame::new(2, 1);
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [0, 0]));
    frame.begin_hud();
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [1, 0]));
    frame.lighting = Some(CanvasLighting {
        ambient: [0.25; 3],
        lights: Vec::new(),
    });
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_near(rgb(&image, 2, 0, 0), grey(0.25), "lit");
    assert_eq!(rgb(&image, 2, 1, 0), [255; 3], "the HUD is unlit");
}

#[test]
fn overlay_lighting_keeps_the_world() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = world_with_canvas(&device);
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    canvas.submit(CanvasFrame::new(16, 12).over_world());
    let world = capture(&mut r, &view);
    let mut frame = CanvasFrame::new(16, 12).over_world();
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [4, 3]).sized([8, 6]));
    frame.lighting = Some(CanvasLighting {
        ambient: [0.25; 3],
        lights: Vec::new(),
    });
    canvas.submit(frame);
    let over = capture(&mut r, &view);
    assert_near(
        rgb(&over, 64, 32, 24),
        grey(0.25),
        "the canvas's quad is darkened",
    );
    assert_eq!(rgb(&over, 64, 2, 2), rgb(&world, 64, 2, 2));
    assert_eq!(rgb(&over, 64, 60, 44), rgb(&world, 64, 60, 44));
}

#[test]
fn light_never_brightens_past_full() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let lit = |canvas: &Canvas2d| {
        let grey_texel = canvas.add_texture(1, 1, vec![128, 128, 128, 255]).unwrap();
        let mut frame = CanvasFrame::new(1, 1);
        frame.push(CanvasQuad::new(grey_texel, [0, 0, 1, 1], [0, 0]));
        frame.lighting = Some(CanvasLighting {
            ambient: [3.0; 3],
            lights: vec![CanvasLight::new([0.5, 0.5], 4.0, [2.0; 3])],
        });
        canvas.submit(frame);
    };
    let (mut r, canvas, view) = canvas_2d(&device, 1, 1);
    lit(&canvas);
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 1, 0, 0), [128; 3], "the light is clamped to 1");
    // An 8-bit output clamps in hardware; an scRGB one does not, so the shader must.
    let desc = RendererDesc {
        output_format: Format::Rgba16Float,
        settings: RendererSettings {
            pipeline: PipelineKind::Forward2d,
            ..RendererSettings::default()
        },
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    lit(&canvas);
    let texels = r
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .expect("frame")
        .to_f32()
        .expect("floats");
    for (k, got) in texels[0][..3].iter().enumerate() {
        assert!(
            (got - linear(128)).abs() < 0.01,
            "scRGB channel {k}: {got} vs {}",
            linear(128)
        );
    }
}

#[test]
fn bad_lights_are_skipped_like_light_at() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 16, 16);
    let mut nan_falloff = CanvasLight::new([4.0, 4.0], 6.0, [1.0; 3]);
    nan_falloff.falloff = f32::NAN;
    let frames = [
        vec![
            CanvasLight::new([8.0, 8.0], f32::INFINITY, [1.0; 3]),
            CanvasLight::new([f32::NAN, 8.0], 6.0, [1.0; 3]),
            CanvasLight::new([8.0, 8.0], 6.0, [f32::INFINITY; 3]),
            CanvasLight::new([8.0, 8.0], 6.0, [f32::NAN; 3]),
            nan_falloff,
            CanvasLight::new([5.0, 11.0], 7.0, [0.6, 0.4, 0.2]),
        ],
        // A finite but huge radius lights every pixel fully.
        vec![CanvasLight::new([8.0, 8.0], 1e30, [1.0; 3])],
        // Far off the canvas: nothing.
        vec![CanvasLight::new([-1e20, 8.0], 10.0, [1.0; 3])],
    ];
    for lights in frames {
        let lighting = CanvasLighting {
            ambient: [0.2, f32::NAN, 0.2],
            lights,
        };
        let mut frame = CanvasFrame::new(16, 16);
        frame.clear = [1.0; 4];
        frame.lighting = Some(lighting.clone());
        canvas.submit(frame);
        let image = capture(&mut r, &view);
        for y in 0..16 {
            for x in 0..16 {
                let want = light_at(&lighting, [x, y]).map(srgb);
                let got = rgb(&image, 16, x, y);
                for k in 0..3 {
                    assert!(
                        got[k].abs_diff(want[k]) <= 2,
                        "({x}, {y}): {got:?} vs {want:?}"
                    );
                }
            }
        }
    }
}

const FOUR: [[u8; 4]; 4] = [
    [255, 0, 0, 255],
    [0, 255, 0, 255],
    [0, 0, 255, 255],
    [200, 100, 50, 255],
];

#[test]
fn indexed_texture_draws_its_palette() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    let palette = canvas.add_palette(&FOUR).unwrap();
    let t = canvas
        .add_indexed_texture(4, 1, vec![3, 2, 1, 0], palette)
        .unwrap();
    let mut frame = CanvasFrame::new(4, 1);
    frame.push(CanvasQuad::new(t, [0, 0, 4, 1], [0, 0]));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    for x in 0..4 {
        let [cr, cg, cb, _] = FOUR[3 - x as usize];
        assert_eq!(rgb(&image, 4, x, 0), [cr, cg, cb], "pixel {x}");
    }
}

#[test]
fn palette_update_changes_the_next_frame() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 2, 1);
    let mut colours = FOUR.to_vec();
    let palette = canvas.add_palette(&colours).unwrap();
    let t = canvas
        .add_indexed_texture(2, 1, vec![0, 1], palette)
        .unwrap();
    let mut frame = CanvasFrame::new(2, 1);
    frame.push(CanvasQuad::new(t, [0, 0, 2, 1], [0, 0]));
    canvas.submit(frame);
    let before = capture(&mut r, &view);
    assert_eq!(rgb(&before, 2, 0, 0), [255, 0, 0]);
    assert_eq!(rgb(&before, 2, 1, 0), [0, 255, 0]);
    cycle_palette(&mut colours, 0..2, 1);
    canvas.update_palette(palette, &colours).unwrap();
    let after = capture(&mut r, &view);
    assert_eq!(rgb(&after, 2, 0, 0), [0, 255, 0]);
    assert_eq!(rgb(&after, 2, 1, 0), [255, 0, 0]);
}

#[test]
fn quad_palette_overrides_the_textures_own() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 2, 1);
    let own = canvas.add_palette(&FOUR).unwrap();
    let other = canvas.add_palette(&[[10, 20, 30, 255]]).unwrap();
    let t = canvas.add_indexed_texture(1, 1, vec![0], own).unwrap();
    let mut frame = CanvasFrame::new(2, 1);
    frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [0, 0]));
    frame.push(CanvasQuad::new(t, [0, 0, 1, 1], [1, 0]).with_palette(other));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 2, 0, 0), [255, 0, 0]);
    assert_eq!(rgb(&image, 2, 1, 0), [10, 20, 30]);
}

#[test]
fn rotated_indexed_quad_stays_on_the_grid() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 8, 8);
    let palette = canvas.add_palette(&FOUR).unwrap();
    let indices = vec![0, 1, 2, 3, 3, 2, 1, 0];
    let rgba: Vec<u8> = indices.iter().flat_map(|&i| FOUR[i as usize]).collect();
    let indexed = canvas.add_indexed_texture(4, 2, indices, palette).unwrap();
    let plain = canvas.add_texture(4, 2, rgba).unwrap();
    let draw = |texture| {
        let mut frame = CanvasFrame::new(8, 8);
        frame.push(
            CanvasQuad::new(texture, [0, 0, 4, 2], [2, 3]).rotated(std::f32::consts::FRAC_PI_2),
        );
        frame
    };
    canvas.submit(draw(plain));
    let want = capture(&mut r, &view);
    canvas.submit(draw(indexed));
    let got = capture(&mut r, &view);
    assert_eq!(got, want);
    // The turned quad is two pixels wide and four tall about its centre (4, 4).
    assert_eq!(rgb(&got, 8, 3, 2), rgb(&want, 8, 3, 2));
    assert_ne!(rgb(&got, 8, 3, 2), rgb(&got, 8, 0, 0));
}

#[test]
fn indexed_quads_blend_like_rgba() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let colour = [200, 100, 50, 160];
    // Each blend in a 4-pixel square, side by side.
    let with = |base: &CanvasFrame, texture| {
        let mut frame = base.clone();
        let blends = [
            CanvasBlend::Alpha,
            CanvasBlend::Additive,
            CanvasBlend::Multiply,
        ];
        for (x, blend) in blends.into_iter().enumerate() {
            frame.push(
                CanvasQuad::new(texture, [0, 0, 1, 1], [x as i32 * 4, 0])
                    .sized([4, 4])
                    .tinted([0.5, 1.0, 0.8, 0.9])
                    .blended(blend),
            );
        }
        frame
    };
    let mut own = CanvasFrame::new(12, 4);
    own.clear = [0.4, 0.5, 0.6, 1.0];
    let (r, canvas, view) = canvas_2d(&device, 12, 4);
    let (world_r, world_canvas, world_view) = world_with_canvas(&device);
    // On the canvas's own background, and premultiplied over a world.
    for (mut r, canvas, view, base) in [
        (r, canvas, view, own),
        (
            world_r,
            world_canvas,
            world_view,
            CanvasFrame::new(12, 4).over_world(),
        ),
    ] {
        let palette = canvas.add_palette(&[[0; 4], colour]).unwrap();
        let indexed = canvas.add_indexed_texture(1, 1, vec![1], palette).unwrap();
        let plain = canvas.add_texture(1, 1, colour.to_vec()).unwrap();
        canvas.submit(with(&base, plain));
        let want = capture(&mut r, &view);
        canvas.submit(with(&base, indexed));
        assert_eq!(capture(&mut r, &view), want);
    }
}

#[test]
fn indices_past_the_palette_are_transparent() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    let two = canvas
        .add_palette(&[[255, 0, 0, 255], [0, 255, 0, 255]])
        .unwrap();
    let t = canvas
        .add_indexed_texture(4, 1, vec![0, 1, 2, 255], two)
        .unwrap();
    let mut frame = CanvasFrame::new(4, 1);
    frame.clear = [0.0, 0.0, 1.0, 1.0];
    frame.push(CanvasQuad::new(t, [0, 0, 4, 1], [0, 0]));
    canvas.submit(frame.clone());
    let image = capture(&mut r, &view);
    let got: Vec<_> = (0..4).map(|x| rgb(&image, 4, x, 0)).collect();
    assert_eq!(got, [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 0, 255]]);
    // A full palette: index 255 reads entry 255.
    let mut full = vec![[0, 0, 0, 255]; PALETTE_ENTRIES];
    full[255] = [10, 200, 30, 255];
    let full = canvas.add_palette(&full).unwrap();
    frame.quads[0] = frame.quads[0].with_palette(full);
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 4, 3, 0), [10, 200, 30]);
}

#[test]
fn turned_atlas_frames_never_show_their_neighbour() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 24, 24);
    let palette = canvas
        .add_palette(&[[0; 4], [255, 0, 0, 255], [0, 255, 0, 255]])
        .unwrap();
    // Frame A (red) at x 0..4, frame B (green) at x 4..8.
    let atlas: Vec<u8> = (0..4).flat_map(|_| [1, 1, 1, 1, 2, 2, 2, 2]).collect();
    let t = canvas.add_indexed_texture(8, 4, atlas, palette).unwrap();
    for (k, angle) in [0.3f32, 1.1, 2.0, 2.9, 4.0, 5.5].into_iter().enumerate() {
        for (flip, size) in [(false, [9, 7]), (true, [13, 13]), (false, [5, 11])] {
            let mut frame = CanvasFrame::new(24, 24);
            frame.push(
                CanvasQuad::new(t, [0, 0, 4, 4], [4, 4])
                    .sized(size)
                    .flipped_x(flip)
                    .rotated(angle + k as f32 * 0.01),
            );
            canvas.submit(frame);
            let image = capture(&mut r, &view);
            let pixels: Vec<_> = image.chunks(4).map(|p| [p[0], p[1], p[2]]).collect();
            assert!(
                !pixels.iter().any(|p| p[1] > p[0] && p[1] > 128),
                "frame B shows at angle {angle}, flip {flip}, size {size:?}"
            );
            assert!(pixels.contains(&[255, 0, 0]), "frame A is drawn");
        }
    }
}

#[test]
fn indexed_src_past_the_texture_reads_the_edge() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    // Index 0 is transparent, so a read outside the texture that came back as 0 would show.
    let palette = canvas
        .add_palette(&[[0; 4], [255, 0, 0, 255], [0, 255, 0, 255]])
        .unwrap();
    let indexed = canvas
        .add_indexed_texture(2, 1, vec![1, 2], palette)
        .unwrap();
    let plain = canvas
        .add_texture(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255])
        .unwrap();
    let draw = |texture| {
        let mut frame = CanvasFrame::new(4, 1);
        frame.clear = [0.0, 0.0, 1.0, 1.0];
        frame.push(CanvasQuad::new(texture, [0, 0, 4, 1], [0, 0]));
        frame
    };
    canvas.submit(draw(plain));
    let want = capture(&mut r, &view);
    canvas.submit(draw(indexed));
    let got = capture(&mut r, &view);
    assert_eq!(got, want, "both clamp to the edge texel");
    assert_eq!(rgb(&got, 4, 3, 0), [0, 255, 0]);
}

/// REND-27: a streaming texture the device refuses stays queued and fails each frame, while the
/// other streams are still made and drawn; once it is removed, frames succeed again.
#[test]
fn a_refused_streaming_texture_stays_queued_without_blocking_the_others() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = renderer_2d(&device);
    let feature = Canvas2dFeature::new();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    // Wider than any adapter's largest 2D texture, so every create fails validation.
    let refused = canvas.create_streaming_texture(1 << 20, 1).unwrap();
    let tex = canvas.create_streaming_texture(2, 2).unwrap();
    canvas
        .write_texture(tex, &[255, 0, 0, 255].repeat(4))
        .unwrap();
    let mut frame = CanvasFrame::new(2, 2);
    frame.clear = [0.0, 0.0, 1.0, 1.0];
    frame.push(CanvasQuad::new(tex, [0, 0, 2, 2], [0, 0]));
    canvas.submit(frame);
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 2, 2);
    for _ in 0..2 {
        assert!(
            r.render_and_capture(std::slice::from_ref(&view), ViewId(0))
                .is_err(),
            "the refused texture fails every frame it is queued"
        );
    }
    canvas.remove_texture(refused);
    let image = capture(&mut r, &view);
    assert_eq!(
        &image[..3],
        &[255, 0, 0],
        "the other stream was made and written"
    );
    let _ = device.take_validation_errors();
}

/// ISO-07c: a painted texture is filled on the GPU each frame, before the quads that sample
/// it: by a render pass into it, or by a copy from a plain RGBA8 texture, which keeps the bytes.
#[test]
fn painted_textures_fill_on_the_gpu_before_the_quads() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use euc_rhi::{ColorAttachment, RenderPassDesc, TextureDesc, TextureRegion, TextureUsage};

    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut r, canvas, view) = canvas_2d(&device, 4, 1);
    let paints = Arc::new(AtomicU32::new(0));
    let counted = paints.clone();
    let cleared = canvas
        .create_painted_texture(2, 1, move |p| {
            // Red on the first frame, green after.
            let again = counted.fetch_add(1, Ordering::Relaxed) > 0;
            let colour = if again {
                [0.0, 1.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0, 1.0]
            };
            assert_eq!((p.width, p.height), (2, 1));
            p.encoder.begin_render_pass(&RenderPassDesc {
                label: "test.paint".into(),
                color: vec![ColorAttachment::clear(p.target, colour)],
                depth: None,
                timestamps: None,
            });
            p.encoder.end_render_pass();
        })
        .unwrap();
    let source = device
        .create_texture(&TextureDesc::d2(
            "test.paint.source",
            2,
            1,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
        ))
        .unwrap();
    device
        .write_texture(
            source,
            &TextureRegion::full(2, 1),
            &[10, 120, 200, 255, 0, 0, 0, 0],
            None,
        )
        .unwrap();
    let copied = canvas
        .create_painted_texture(2, 1, move |p| {
            p.encoder.copy_texture(
                source,
                &TextureRegion::full(2, 1),
                p.target,
                &TextureRegion::full(2, 1),
            );
        })
        .unwrap();
    assert!(canvas.is_painted(copied));
    let mut frame = CanvasFrame::new(4, 1);
    frame.clear = [0.0, 0.0, 1.0, 1.0];
    frame.push(CanvasQuad::new(cleared, [0, 0, 2, 1], [0, 0]));
    frame.push(CanvasQuad::new(copied, [0, 0, 2, 1], [2, 0]));
    canvas.submit(frame);
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 4, 0, 0), [255, 0, 0], "painted by a pass");
    assert_eq!(rgb(&image, 4, 2, 0), [10, 120, 200], "copied byte for byte");
    assert_eq!(
        rgb(&image, 4, 3, 0),
        [0, 0, 255],
        "a transparent copied texel"
    );
    assert!(r.graph_json().unwrap().contains(Canvas2dFeature::PAINT));
    // The next frame paints again, before its quads.
    let image = capture(&mut r, &view);
    assert_eq!(rgb(&image, 4, 1, 0), [0, 255, 0], "painted again");
    assert_eq!(paints.load(Ordering::Relaxed), 2);
    // Removed, it is no longer painted and the pass goes.
    canvas.remove_texture(cleared);
    canvas.remove_texture(copied);
    canvas.submit(CanvasFrame::new(4, 1));
    capture(&mut r, &view);
    assert_eq!(paints.load(Ordering::Relaxed), 2);
    assert!(!r.graph_json().unwrap().contains(Canvas2dFeature::PAINT));
    assert!(device.take_validation_errors().is_empty());
    device.destroy_texture(source);
}

/// A stand-in for the UI: draws over the output at `Ui`, as `euc_ui` does.
struct UiStandIn;

impl euc_renderer::RenderFeature for UiStandIn {
    fn name(&self) -> &'static str {
        "test.ui"
    }

    fn uses(&self) -> Vec<euc_renderer::ResourceUse> {
        vec![euc_renderer::ResourceUse::new(
            euc_renderer::InsertionPoint::Ui,
            euc_renderer::OUTPUT,
            euc_renderer::UseKind::Modify,
        )]
    }

    fn build(
        &mut self,
        _view: &View,
        graph: &mut euc_renderer::RenderGraph,
        _ctx: &euc_renderer::BuildContext<'_>,
    ) {
        graph.add_pass(
            "test.ui",
            euc_renderer::InsertionPoint::Ui,
            euc_renderer::PassKind::Raster,
            |pass| {
                if let Some(output) = pass.texture(euc_renderer::OUTPUT) {
                    pass.color_target(0, output, euc_rhi::LoadOp::Load, euc_rhi::StoreOp::Store);
                }
                Box::new(|ctx| {
                    if ctx.begin_render_pass() {
                        ctx.end_render_pass();
                    }
                })
            },
        );
    }
}

/// REND-23. The canvas's passes are at `Overlay`, so they run before the UI's whatever order the
/// two features were added in, as a whole frame and over a world.
#[test]
fn the_canvas_draws_under_the_ui_whatever_order_they_are_added() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    for over_world in [false, true] {
        for ui_first in [false, true] {
            let pipeline = if over_world {
                PipelineKind::Deferred
            } else {
                PipelineKind::Forward2d
            };
            let desc = RendererDesc {
                settings: RendererSettings {
                    pipeline,
                    ..RendererSettings::default()
                },
                ..RendererDesc::default()
            };
            let mut r = Renderer::new(&device, desc).expect("renderer");
            let feature = if over_world {
                Canvas2dFeature::over_world()
            } else {
                Canvas2dFeature::new()
            };
            let canvas = feature.canvas();
            if ui_first {
                r.add_feature(Box::new(UiStandIn)).expect("ui");
                r.add_feature(Box::new(feature)).expect("canvas");
            } else {
                r.add_feature(Box::new(feature)).expect("canvas");
                r.add_feature(Box::new(UiStandIn)).expect("ui");
            }
            let tex = canvas.add_texture(1, 1, vec![255, 0, 0, 255]).unwrap();
            let mut frame = CanvasFrame::new(8, 8);
            if over_world {
                frame = frame.over_world();
            }
            frame.push(CanvasQuad::new(tex, [0, 0, 1, 1], [1, 1]));
            canvas.submit(frame);
            let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 16, 16);
            r.render_and_capture(std::slice::from_ref(&view), ViewId(0))
                .expect("frame");
            let passes = &r.last_report().passes;
            let case = format!("over_world {over_world}, ui first {ui_first}: {passes:?}");
            let ui = passes
                .iter()
                .position(|p| p.ends_with("test.ui"))
                .expect(&case);
            let canvas_passes: Vec<usize> = passes
                .iter()
                .enumerate()
                .filter(|(_, p)| p.contains("canvas2d"))
                .map(|(i, _)| i)
                .collect();
            assert!(!canvas_passes.is_empty(), "{case}");
            assert!(canvas_passes.iter().all(|&i| i < ui), "{case}");
            if over_world {
                let post = passes
                    .iter()
                    .position(|p| p.ends_with("renderer.tonemap"))
                    .expect(&case);
                assert!(canvas_passes.iter().all(|&i| post < i), "{case}");
            }
        }
    }
}

/// "Hello" in the engine's TrueType UI font at 24 and 48 pixels, white with a dark outline over
/// a mid blue, against `tests/goldens/canvas_ttf_text.png` (FLIP on a software driver;
/// `EUC_CANVAS_BLESS=1` rewrites it). The text is smooth: its edges have in-between greys.
#[test]
fn truetype_text_draws_with_an_outline() {
    use euc_renderer::TextStyle;
    use euc_verify::image::{flip, Image, DEFAULT_PPD};
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (w, h) = (160u32, 96u32);
    let (mut r, canvas, view) = canvas_2d(&device, w, h);
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .unwrap();
    let font = canvas.add_font(bytes).unwrap();
    let mut frame = CanvasFrame::new(w, h);
    frame.clear = [0.05, 0.1, 0.3, 1.0];
    let style = TextStyle::new([1.0; 4]).outlined([0.0, 0.0, 0.0, 1.0]);
    frame.text(&font, "Hello", [6.0, 4.0], 24.0, &style);
    frame.text(&font, "Hello", [6.0, 34.0], 48.0, &style);
    canvas.submit(frame);
    let image = r
        .render_and_capture(std::slice::from_ref(&view), ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap();
    // White ink, black outline and in-between edge greys are all present.
    let (mut white, mut black, mut edge) = (0, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let p = rgb(&image, w, x, y);
            let neutral = p[0].abs_diff(p[1]) < 8 && p[1].abs_diff(p[2]) < 8;
            match (neutral, p[0]) {
                (true, 230..) => white += 1,
                (true, ..12) => black += 1,
                (true, 60..200) => edge += 1,
                _ => {}
            }
        }
    }
    assert!(
        white > 300 && black > 300 && edge > 40,
        "{white} {black} {edge}"
    );
    if !device.info().is_software() {
        return;
    }
    let image = Image::new(w, h, image).unwrap();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/canvas_ttf_text.png");
    if std::env::var_os("EUC_CANVAS_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        return;
    }
    let golden = Image::load_png(&path).expect("bless with EUC_CANVAS_BLESS=1");
    let result = flip(&golden, &image, DEFAULT_PPD, &[]).unwrap();
    assert!(result.mean <= 0.01, "FLIP {result:?}");
}
