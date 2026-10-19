//! GPU test of the pixel canvas on whatever adapter is present (lavapipe in CI). Returns early
//! when there is no adapter.

use mer_math::WorldPos;
use mer_renderer::{
    Canvas2dFeature, CanvasFrame, CanvasQuad, PipelineKind, Renderer, RendererDesc,
    RendererSettings, SpriteFeature, View, ViewId,
};
use mer_rhi::Device;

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
