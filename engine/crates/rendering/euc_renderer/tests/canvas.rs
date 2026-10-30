//! GPU test of the pixel canvas on whatever adapter is present (lavapipe in CI). Returns early
//! when there is no adapter.

use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    Canvas2dFeature, CanvasFrame, CanvasQuad, InstanceDesc, MaterialParams, MeshData, PipelineKind,
    Renderer, RendererDesc, RendererSettings, SpriteFeature, View, ViewId,
};
use euc_rhi::Device;

#[test]
fn the_canvas_draws_pixel_art_scaled_by_whole_pixels_with_borders() {
    let Ok(device) = Device::headless() else {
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
    let Ok(device) = Device::headless() else {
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

#[test]
fn overlay_composites_premultiplied() {
    let Ok(device) = Device::headless() else {
        return;
    };
    // A red cube in a 3D world, and the canvas over it.
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = Canvas2dFeature::over_world();
    let canvas = feature.canvas();
    r.add_feature(Box::new(feature)).expect("canvas");
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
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

#[test]
fn translucent_background_blends_over_the_border() {
    let Ok(device) = Device::headless() else {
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
