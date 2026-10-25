//! Sprites: the renderer for one target format, recording into an open pass, and offscreen
//! rendering into a black image of the asked size.

use euc_rhi::*;

use crate::util::*;

/// Clip-space corners of the whole target: top left, top right, bottom right, bottom left.
const CORNERS: [[f32; 2]; 4] = [[-1.0, 1.0], [1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]];

/// A one-texel red atlas drawn over the screen with a white tint. The corner list repeats so
/// that it reads as whole triangles and as whole quads: either way the first triangle is the
/// top-right half of the target.
fn red_draw() -> SpriteDraw {
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let vertices = (0..3)
        .flat_map(|_| {
            CORNERS.iter().zip(uvs).map(|(pos, uv)| SpriteVertex {
                pos: *pos,
                uv,
                color: [1.0, 1.0, 1.0, 1.0],
            })
        })
        .collect();
    SpriteDraw {
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 255],
        vertices,
    }
}

#[test]
fn an_empty_draw_renders_black_of_the_asked_size() {
    if device().is_none() {
        return;
    }
    let draw = SpriteDraw {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
        vertices: Vec::new(),
    };
    let rgba = render_sprites_offscreen(&draw, 6, 3).unwrap();
    assert_eq!(rgba.len(), 6 * 3 * 4);
    assert!(
        rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]),
        "{rgba:?}"
    );
}

#[test]
fn sprites_sample_their_atlas() {
    if device().is_none() {
        return;
    }
    let rgba = render_sprites_offscreen(&red_draw(), 8, 8).unwrap();
    // Inside the first triangle under either reading.
    assert_eq!(pixel(&rgba, 8, 6, 1)[..3], [255, 0, 0]);
    for p in rgba.as_chunks::<4>().0 {
        assert!(p[..3] == [255, 0, 0] || p[..3] == [0, 0, 0], "{p:?}");
    }
}

#[test]
fn the_renderer_keeps_its_format() {
    let Some(device) = device() else { return };
    for format in [
        Format::Rgba8Unorm,
        Format::Bgra8UnormSrgb,
        Format::Rgba16Float,
    ] {
        let renderer = SpriteRenderer::new(&device, format).unwrap();
        assert_eq!(renderer.format(), format);
    }
}

#[test]
fn recording_into_an_open_pass_draws() {
    let Some(device) = device() else { return };
    let renderer = SpriteRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let texture = target(&device, 8, 8, Format::Rgba8Unorm);
    let draw = red_draw();
    let mut result = None;
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.sprites".into(),
            color: vec![ColorAttachment::clear(texture, [0.0, 0.0, 0.0, 1.0])],
            ..RenderPassDesc::default()
        });
        result = Some(renderer.record(encoder, &draw));
        encoder.end_render_pass();
    });
    result.unwrap().unwrap();
    let rgba = device.read_texture_rgba8(texture).unwrap();
    assert_eq!(pixel(&rgba, 8, 6, 1), [255, 0, 0, 255]);
    no_errors(&device);
}

#[test]
fn recording_outside_a_pass_is_refused_not_a_panic() {
    let Some(device) = device() else { return };
    let renderer = SpriteRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let mut encoder = device.encoder(QueueKind::Graphics);
    let before = device.validation_error_count();
    let result = renderer.record(&mut encoder, &red_draw());
    let list = encoder.finish();
    assert!(result.is_err() || device.validation_error_count() > before);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
}

#[test]
fn sprite_frames_free_their_buffers() {
    let Some(device) = device() else { return };
    let renderer = SpriteRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let texture = target(&device, 8, 8, Format::Rgba8Unorm);
    let draw = red_draw();
    let start = device.memory_report();
    for frame in 0..5u64 {
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.sprites".into(),
                color: vec![ColorAttachment::clear(texture, [0.0; 4])],
                ..RenderPassDesc::default()
            });
            renderer.record(encoder, &draw).unwrap();
            encoder.end_render_pass();
        });
        device.end_frame(frame);
    }
    device.wait_idle().unwrap();
    device.collect_garbage();
    let end = device.memory_report();
    assert_eq!((end.buffers, end.textures), (start.buffers, start.textures));
}
