//! Sprites: the renderer for one target format, recording into an open pass, and offscreen
//! rendering into a black image of the asked size.

use crate::target::*;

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

/// PKG-28: one kept atlas and one kept vertex buffer, rewritten between submits with no wait
/// in between, draw each frame's own quad into that frame's target: the queued copy of a
/// rewrite lands after the frames already submitted have read the buffer.
#[test]
fn a_kept_buffer_rewritten_between_submits_draws_each_frames_quad() {
    let Some(device) = device() else { return };
    let renderer = SpriteRenderer::new(&device, Format::Rgba8Unorm).unwrap();
    let atlas = device
        .create_texture(&TextureDesc::d2(
            "cts.sprites.kept_atlas",
            1,
            1,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    device
        .write_texture(atlas, &TextureRegion::full(1, 1), &[255; 4], None)
        .unwrap();
    const FRAMES: usize = 8;
    const SIZE: u32 = 8;
    let vertices = device
        .create_buffer(&BufferDesc::new(
            "cts.sprites.kept_vertices",
            6 * SpriteVertex::STRIDE,
            BufferUsage::VERTEX | BufferUsage::COPY_DST,
        ))
        .unwrap();
    // Frame `i` draws a full-height quad over column `i` only, in its own colour.
    let colour = |i: usize| {
        [
            (i as f32 + 1.0) / FRAMES as f32,
            1.0 - i as f32 / 8.0,
            0.0,
            1.0,
        ]
    };
    let targets: Vec<_> = (0..FRAMES)
        .map(|_| target(&device, SIZE, SIZE, Format::Rgba8Unorm))
        .collect();
    let mut bytes = Vec::new();
    for (i, texture) in targets.iter().enumerate() {
        let step = 2.0 / SIZE as f32;
        let (x0, x1) = (-1.0 + step * i as f32, -1.0 + step * (i as f32 + 1.0));
        bytes.clear();
        for (x, y) in [
            (x0, -1.0),
            (x1, -1.0),
            (x1, 1.0),
            (x0, -1.0),
            (x1, 1.0),
            (x0, 1.0),
        ] {
            SpriteVertex {
                pos: [x, y],
                uv: [0.5, 0.5],
                color: colour(i),
            }
            .write_bytes(&mut bytes);
        }
        device.write_buffer(vertices, 0, &bytes).unwrap();
        device.submit_with("cts.sprites.kept", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.sprites.kept".into(),
                color: vec![ColorAttachment::clear(*texture, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            renderer.record_kept(encoder, atlas, vertices, 6);
            encoder.end_render_pass();
        });
    }
    for (i, texture) in targets.iter().enumerate() {
        let rgba = device.read_texture_rgba8(*texture).unwrap();
        for x in 0..SIZE {
            let lit = pixel(&rgba, SIZE, x, 4)[..3] != [0, 0, 0];
            assert_eq!(lit, x as usize == i, "frame {i}, column {x}: {rgba:?}");
        }
        let want = colour(i).map(|c| (c * 255.0).round() as i32);
        let got = pixel(&rgba, SIZE, i as u32, 4);
        for c in 0..3 {
            assert!(
                (got[c] as i32 - want[c]).abs() <= 1,
                "frame {i}: {got:?} vs {want:?}"
            );
        }
        device.destroy_texture(*texture);
    }
    device.destroy_buffer(vertices);
    device.destroy_texture(atlas);
    no_errors(&device);
}

/// POST-40: a frame drawn small fills a larger target, blended between its pixels and opaque
/// whatever the image's alpha, and its image is kept until its size changes.
#[test]
fn an_enlarger_fills_a_larger_target() {
    let Some(device) = device() else { return };
    let mut enlarger = Enlarger::new(&device, Format::Rgba8Unorm).unwrap();
    let target = device
        .create_texture(&TextureDesc::d2(
            "cts.enlarge",
            8,
            4,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    // Before the first image there is nothing to enlarge.
    enlarger.enlarge(target);

    let image = enlarger.image([2, 1]).unwrap();
    assert_eq!(enlarger.image([2, 1]).unwrap(), image);
    let paint = |image, color| {
        device.submit_with("cts.enlarge.paint", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.enlarge.paint".into(),
                color: vec![ColorAttachment::clear(image, [0.0, 0.0, 0.0, 0.0])],
                ..RenderPassDesc::default()
            });
            encoder.set_scissor(1, 0, 1, 1);
            sprites_over(&device, encoder, color);
            encoder.end_render_pass();
        });
    };
    paint(image, [1.0, 0.0, 0.0, 1.0]);
    enlarger.enlarge(target);
    let rgba = device.read_texture_rgba8(target).unwrap();
    let row: Vec<u8> = (0..8).map(|x| pixel(&rgba, 8, x, 2)[0]).collect();
    // The left pixel's half is black, the right one's red, blended between their centres.
    assert_eq!(
        (row[0], row[1], row[6], row[7]),
        (0, 0, 255, 255),
        "{row:?}"
    );
    assert!(row.is_sorted() && row[3] > 60 && row[4] < 195, "{row:?}");
    assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));

    // Another size is another image.
    assert_ne!(enlarger.image([4, 2]).unwrap(), image);
    device.destroy_texture(target);
}

/// Draws [`red_draw`] tinted `color` in an open pass.
fn sprites_over(device: &Device, encoder: &mut CommandEncoder, color: [f32; 4]) {
    let mut draw = red_draw();
    for vertex in &mut draw.vertices {
        vertex.color = color;
    }
    let sprites = SpriteRenderer::new(device, Format::Rgba8Unorm).unwrap();
    sprites.record(encoder, &draw).unwrap();
}
