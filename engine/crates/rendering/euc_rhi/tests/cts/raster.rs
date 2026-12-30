//! Graphics pipeline state as the GPU applies it: topologies, culling and winding, wireframe
//! where the caps allow it, blend modes and write masks, depth tests and writes, read-only
//! depth, MSAA resolve, several colour targets, and vertex buffer layouts and step modes.

use crate::target::*;

use crate::util::*;

/// A pipeline whose vertices are `positions` (clip space, indexed by vertex) and whose
/// fragments are white.
fn shape(
    device: &Device,
    library: &ShaderLibrary,
    positions: &[[f32; 2]],
    raster: RasterState,
) -> PipelineHandle {
    let list = positions
        .iter()
        .map(|[x, y]| format!("vec2<f32>({}, {})", lit(*x), lit(*y)))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "@vertex fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {{\n\
         var p = array<vec2<f32>, {n}>({list});\n\
         return vec4<f32>(p[v], 0.5, 1.0);\n\
         }}\n\
         @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(1.0, 1.0, 1.0, 1.0); }}\n",
        n = positions.len(),
    );
    let mut desc = GraphicsPipelineDesc::new("cts.shape", library.stage(&source, "vs"));
    desc.fragment = Some(library.stage(&source, "fs"));
    desc.raster = raster;
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    ready(device, library, PipelineDesc::Graphics(desc))
}

/// Draws `count` vertices of `pipeline` into a cleared black 8×8 target; returns its RGBA bytes.
fn draw8(device: &Device, pipeline: PipelineHandle, count: u32) -> Vec<u8> {
    let target = target(device, 8, 8, Format::Rgba8Unorm);
    submit(device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.shape".into(),
            color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.draw(count, 1, 0, 0);
        encoder.end_render_pass();
    });
    device.read_texture_rgba8(target).unwrap()
}

fn lit_count(rgba: &[u8]) -> usize {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] == 255)
        .count()
}

const QUAD: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]];
const CCW: [[f32; 2]; 3] = [[-1.0, -1.0], [3.0, -1.0], [-1.0, 3.0]];
const CW: [[f32; 2]; 3] = [[-1.0, -1.0], [-1.0, 3.0], [3.0, -1.0]];

#[test]
fn triangle_strips_share_vertices() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let strip = shape(
        &device,
        &library,
        &QUAD,
        RasterState {
            topology: PrimitiveTopology::TriangleStrip,
            ..RasterState::default()
        },
    );
    assert_eq!(lit_count(&draw8(&device, strip, 4)), 64);
}

#[test]
fn triangle_lists_take_three_vertices_each() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let list = shape(&device, &library, &QUAD, RasterState::default());
    let rgba = draw8(&device, list, 4);
    // Only (-1,-1), (1,-1), (-1,1): the lower-left half.
    assert_eq!(pixel(&rgba, 8, 0, 7)[0], 255);
    assert_eq!(pixel(&rgba, 8, 7, 0)[0], 0);
    assert!(lit_count(&rgba) < 64);
}

#[test]
fn line_lists_light_a_row() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    // Along the centres of row 4 (clip y = -0.125), from pixel 0 to past pixel 7.
    let line = shape(
        &device,
        &library,
        &[[-1.0, -0.125], [1.0, -0.125]],
        RasterState {
            topology: PrimitiveTopology::LineList,
            ..RasterState::default()
        },
    );
    let rgba = draw8(&device, line, 2);
    for x in 1..7 {
        assert_eq!(pixel(&rgba, 8, x, 4)[0], 255, "x {x}");
    }
    for y in [0, 2, 6] {
        assert!((0..8).all(|x| pixel(&rgba, 8, x, y)[0] == 0), "row {y}");
    }
}

#[test]
fn line_strips_join_their_points() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    // Down column 2 (clip x = -0.375), then along row 6 (clip y = -0.625).
    let strip = shape(
        &device,
        &library,
        &[[-0.375, 1.0], [-0.375, -0.625], [1.0, -0.625]],
        RasterState {
            topology: PrimitiveTopology::LineStrip,
            ..RasterState::default()
        },
    );
    let rgba = draw8(&device, strip, 3);
    for y in 1..5 {
        assert_eq!(pixel(&rgba, 8, 2, y)[0], 255, "column, y {y}");
    }
    for x in 4..7 {
        assert_eq!(pixel(&rgba, 8, x, 6)[0], 255, "row, x {x}");
    }
    assert_eq!(pixel(&rgba, 8, 6, 2)[0], 0);
}

#[test]
fn back_faces_cull_by_winding() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cull_back = RasterState {
        cull: CullMode::Back,
        ..RasterState::default()
    };
    let front = shape(&device, &library, &CCW, cull_back);
    let back = shape(&device, &library, &CW, cull_back);
    assert_eq!(lit_count(&draw8(&device, front, 3)), 64);
    assert_eq!(lit_count(&draw8(&device, back, 3)), 0);
}

#[test]
fn front_face_cw_flips_culling() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cw_front = RasterState {
        cull: CullMode::Back,
        front_face: FrontFace::Cw,
        ..RasterState::default()
    };
    assert_eq!(
        lit_count(&draw8(&device, shape(&device, &library, &CW, cw_front), 3)),
        64
    );
    assert_eq!(
        lit_count(&draw8(&device, shape(&device, &library, &CCW, cw_front), 3)),
        0
    );
}

#[test]
fn front_culling_drops_front_faces() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cull_front = RasterState {
        cull: CullMode::Front,
        ..RasterState::default()
    };
    assert_eq!(
        lit_count(&draw8(
            &device,
            shape(&device, &library, &CCW, cull_front),
            3
        )),
        0
    );
    assert_eq!(
        lit_count(&draw8(
            &device,
            shape(&device, &library, &CW, cull_front),
            3
        )),
        64
    );
}

#[test]
fn no_culling_draws_both_windings() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    for positions in [CCW, CW] {
        let pipeline = shape(&device, &library, &positions, RasterState::default());
        assert_eq!(lit_count(&draw8(&device, pipeline, 3)), 64);
    }
}

#[test]
fn wireframe_draws_edges_only() {
    let Some(device) = device() else { return };
    if !device.caps().wireframe {
        return;
    }
    let library = ShaderLibrary::new();
    let line = shape(
        &device,
        &library,
        &[[-0.875, -0.875], [0.875, -0.875], [-0.875, 0.875]],
        RasterState {
            polygon: PolygonMode::Line,
            ..RasterState::default()
        },
    );
    let rgba = draw8(&device, line, 3);
    let lit = lit_count(&rgba);
    assert!(lit > 0, "the edges draw");
    assert!(lit < 28, "the inside does not: {lit}");
    assert_eq!(pixel(&rgba, 8, 2, 5)[0], 0, "an inner pixel");
}

/// Draws `color` with `target` state over `dst`, returning pixel (1, 1).
fn blended(device: &Device, target_state: ColorTarget, dst: [f64; 4], color: [f32; 4]) -> [u8; 4] {
    let texel = blended_texel(device, target_state, dst, color);
    [texel[0], texel[1], texel[2], texel[3]]
}

/// Like [`blended`], on a target of the state's own format: the texel's bytes as stored.
fn blended_texel(
    device: &Device,
    target_state: ColorTarget,
    dst: [f64; 4],
    color: [f32; 4],
) -> Vec<u8> {
    let library = ShaderLibrary::new();
    let mut desc = fullscreen_desc(&library, color, 0.5, target_state.format);
    desc.color_targets = vec![target_state];
    let pipeline = ready(device, &library, PipelineDesc::Graphics(desc));
    let texture = target(device, 4, 4, target_state.format);
    clear(device, texture, dst);
    draw_fullscreen(device, pipeline, texture);
    let data = device.read_texture(texture, 0, 0).unwrap();
    let texel = target_state.format.block_bytes() as usize;
    let at = (4 + 1) * texel;
    data.bytes[at..at + texel].to_vec()
}

fn near(got: [u8; 4], want: [u8; 3]) {
    for c in 0..3 {
        assert!(got[c].abs_diff(want[c]) <= 1, "{got:?} vs {want:?}");
    }
}

#[test]
fn alpha_blending_mixes_by_source_alpha() {
    let Some(device) = device() else { return };
    let got = blended(
        &device,
        ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Alpha),
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 0.0, 0.5],
    );
    near(got, [128, 0, 128]);
}

#[test]
fn premultiplied_blending_adds_the_source() {
    let Some(device) = device() else { return };
    let got = blended(
        &device,
        ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Premultiplied),
        [0.0, 0.0, 1.0, 1.0],
        [0.5, 0.0, 0.0, 0.5],
    );
    near(got, [128, 0, 128]);
}

#[test]
fn additive_blending_sums() {
    let Some(device) = device() else { return };
    let got = blended(
        &device,
        ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Additive),
        [0.25, 0.25, 0.25, 1.0],
        [0.5, 0.25, 0.0, 0.0],
    );
    near(got, [191, 128, 64]);
}

#[test]
fn multiply_blending_scales_the_destination() {
    let Some(device) = device() else { return };
    // Unorm: 0.5 * (1.0, 0.5, 0.25) per channel; the destination's alpha is kept.
    let got = blended(
        &device,
        ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Multiply),
        [1.0, 0.5, 0.25, 0.75],
        [0.5, 0.5, 1.0, 0.0],
    );
    near(got, [128, 64, 64]);
    assert!(got[3].abs_diff(191) <= 1, "{got:?}");
    // sRGB blends in linear: a linear 0.5 times a linear 0.5 is a linear 0.25, which is
    // sRGB byte 137; the clear and the source are linear values too.
    let got = blended_texel(
        &device,
        ColorTarget::blended(Format::Rgba8UnormSrgb, BlendMode::Multiply),
        [0.5, 1.0, 0.0, 1.0],
        [0.5, 0.5, 1.0, 1.0],
    );
    near([got[0], got[1], got[2], got[3]], [137, 188, 0]);
    assert_eq!(got[3], 255);
}

#[test]
fn max_blending_keeps_the_larger() {
    let Some(device) = device() else { return };
    let got = blended(
        &device,
        ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Max),
        [0.25, 0.75, 0.5, 0.5],
        [0.5, 0.25, 0.5, 0.25],
    );
    near(got, [128, 191, 128]);
    assert!(got[3].abs_diff(128) <= 1, "{got:?}");
    let got = blended_texel(
        &device,
        ColorTarget::blended(Format::R8Unorm, BlendMode::Max),
        [0.25, 0.0, 0.0, 0.0],
        [0.75, 0.0, 0.0, 0.0],
    );
    assert!(got[0].abs_diff(191) <= 1, "{got:?}");
    let got = blended_texel(
        &device,
        ColorTarget::blended(Format::R8Unorm, BlendMode::Max),
        [0.75, 0.0, 0.0, 0.0],
        [0.25, 0.0, 0.0, 0.0],
    );
    assert!(got[0].abs_diff(191) <= 1, "{got:?}");
}

#[test]
fn unblended_targets_replace() {
    let Some(device) = device() else { return };
    let got = blended(
        &device,
        ColorTarget::new(Format::Rgba8Unorm),
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 0.0, 0.0, 0.5],
    );
    assert_eq!(got, [255, 0, 0, 128]);
}

#[test]
fn write_masks_keep_unmasked_channels() {
    let Some(device) = device() else { return };
    let red_only = ColorTarget {
        write_mask: 0b0001,
        ..ColorTarget::new(Format::Rgba8Unorm)
    };
    let got = blended(
        &device,
        red_only,
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 0.0],
    );
    assert_eq!(got, [255, 0, 255, 255]);
    let alpha_green = ColorTarget {
        write_mask: 0b1010,
        ..ColorTarget::new(Format::Rgba8Unorm)
    };
    let got = blended(
        &device,
        alpha_green,
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 0.0],
    );
    assert_eq!(got, [0, 255, 255, 0]);
}

/// A colour target and a depth target, 4×4.
fn color_and_depth(device: &Device, depth_format: Format) -> (Texture, Texture) {
    let color = target(device, 4, 4, Format::Rgba8Unorm);
    let depth = device
        .create_texture(&TextureDesc::d2(
            "cts.depth",
            4,
            4,
            depth_format,
            TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    (color, depth)
}

fn depth_pipeline(
    device: &Device,
    library: &ShaderLibrary,
    color: [f32; 4],
    z: f32,
    depth: DepthState,
) -> PipelineHandle {
    let mut desc = fullscreen_desc(library, color, z, Format::Rgba8Unorm);
    desc.depth = Some(depth);
    ready(device, library, PipelineDesc::Graphics(desc))
}

/// Clears to black and `clear_depth`, then draws `pipelines` in order in one pass.
fn depth_pass(
    device: &Device,
    color: Texture,
    depth: Texture,
    clear_depth: f32,
    pipelines: &[PipelineHandle],
) {
    submit(device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.depth".into(),
            color: vec![ColorAttachment::clear(color, [0.0, 0.0, 0.0, 1.0])],
            depth: Some(DepthAttachment::clear(depth, clear_depth)),
            timestamps: None,
        });
        for pipeline in pipelines {
            encoder.set_pipeline(*pipeline);
            encoder.draw(3, 1, 0, 0);
        }
        encoder.end_render_pass();
    });
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn reverse_z_keeps_the_nearer_draw_in_either_order() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let state = DepthState::reverse_z(Format::Depth32Float, true);
    let near_red = depth_pipeline(&device, &library, RED, 0.8, state);
    let far_green = depth_pipeline(&device, &library, GREEN, 0.2, state);
    for order in [[near_red, far_green], [far_green, near_red]] {
        let (color, depth) = color_and_depth(&device, Format::Depth32Float);
        depth_pass(&device, color, depth, 0.0, &order);
        assert_eq!(
            pixel(&device.read_texture_rgba8(color).unwrap(), 4, 2, 2),
            [255, 0, 0, 255]
        );
        let d = device.read_texture_f32(depth).unwrap()[5][0];
        assert!((d - 0.8).abs() < 1e-6, "{d}");
    }
}

#[test]
fn less_depth_tests_keep_the_smaller_value() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let state = DepthState {
        format: Format::Depth32Float,
        write: true,
        compare: CompareFunction::Less,
        bias: 0,
        bias_slope_scale: 0.0,
    };
    let pipelines = [
        depth_pipeline(&device, &library, RED, 0.6, state),
        depth_pipeline(&device, &library, GREEN, 0.3, state),
        depth_pipeline(&device, &library, BLUE, 0.9, state),
    ];
    let (color, depth) = color_and_depth(&device, Format::Depth32Float);
    depth_pass(&device, color, depth, 1.0, &pipelines);
    assert_eq!(
        pixel(&device.read_texture_rgba8(color).unwrap(), 4, 0, 0),
        [0, 255, 0, 255]
    );
}

#[test]
fn depth_writes_can_be_off() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let tested = |write| DepthState::reverse_z(Format::Depth32Float, write);
    let pipelines = [
        depth_pipeline(&device, &library, RED, 0.8, tested(false)),
        depth_pipeline(&device, &library, GREEN, 0.2, tested(true)),
    ];
    let (color, depth) = color_and_depth(&device, Format::Depth32Float);
    depth_pass(&device, color, depth, 0.0, &pipelines);
    assert_eq!(
        pixel(&device.read_texture_rgba8(color).unwrap(), 4, 3, 3),
        [0, 255, 0, 255]
    );
}

#[test]
fn never_and_always_compare() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let with = |compare| DepthState {
        format: Format::Depth16Unorm,
        write: true,
        compare,
        bias: 0,
        bias_slope_scale: 0.0,
    };
    let pipelines = [
        depth_pipeline(&device, &library, RED, 0.5, with(CompareFunction::Always)),
        depth_pipeline(&device, &library, GREEN, 0.5, with(CompareFunction::Never)),
    ];
    let (color, depth) = color_and_depth(&device, Format::Depth16Unorm);
    depth_pass(&device, color, depth, 0.0, &pipelines);
    assert_eq!(
        pixel(&device.read_texture_rgba8(color).unwrap(), 4, 1, 2),
        [255, 0, 0, 255]
    );
}

#[test]
fn read_only_depth_is_tested_but_kept() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let state = DepthState::reverse_z(Format::Depth32Float, false);
    let near_red = depth_pipeline(&device, &library, RED, 0.8, state);
    let far_green = depth_pipeline(&device, &library, GREEN, 0.2, state);
    let (color, depth) = color_and_depth(&device, Format::Depth32Float);
    depth_pass(&device, color, depth, 0.5, &[]);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.read_only".into(),
            color: vec![ColorAttachment::load(color)],
            depth: Some(DepthAttachment {
                read_only: true,
                ..DepthAttachment::load(depth)
            }),
            timestamps: None,
        });
        encoder.set_pipeline(far_green);
        encoder.draw(3, 1, 0, 0);
        encoder.set_pipeline(near_red);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
    });
    assert_eq!(
        pixel(&device.read_texture_rgba8(color).unwrap(), 4, 1, 1),
        [255, 0, 0, 255]
    );
    let d = device.read_texture_f32(depth).unwrap()[0][0];
    assert!((d - 0.5).abs() < 1e-6, "{d}");
}

#[test]
fn msaa_targets_resolve() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let mut desc = fullscreen_desc(&library, [0.0, 0.5, 1.0, 1.0], 0.5, Format::Rgba8Unorm);
    desc.samples = 4;
    let pipeline = ready(&device, &library, PipelineDesc::Graphics(desc));
    let mut msaa_desc = TextureDesc::d2(
        "cts.msaa",
        4,
        4,
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET,
    );
    msaa_desc.samples = 4;
    let msaa = device.create_texture(&msaa_desc).unwrap();
    let resolved = target(&device, 4, 4, Format::Rgba8Unorm);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.msaa".into(),
            color: vec![ColorAttachment {
                resolve: Some(resolved.into()),
                ..ColorAttachment::clear(msaa, [1.0, 0.0, 0.0, 1.0])
            }],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
    });
    let rgba = device.read_texture_rgba8(resolved).unwrap();
    for p in rgba.as_chunks::<4>().0 {
        assert!(p[0] == 0 && p[1].abs_diff(128) <= 1 && p[2] == 255, "{p:?}");
    }
    no_errors(&device);
}

#[test]
fn several_colour_targets_take_their_outputs() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let source = r#"
@vertex fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i32(v & 1u) * 4 - 1), f32(i32(v >> 1u) * 4 - 1), 0.5, 1.0);
}
struct Out { @location(0) a: vec4<f32>, @location(1) b: vec4<f32>, @location(2) c: vec4<u32> }
@fragment fn fs() -> Out {
    return Out(vec4<f32>(1.0, 0.0, 0.0, 1.0), vec4<f32>(0.25, 0.5, 0.75, 1.0), vec4<u32>(7u, 0u, 0u, 0u));
}"#;
    let mut desc = GraphicsPipelineDesc::new("cts.mrt", library.stage(source, "vs"));
    desc.fragment = Some(library.stage(source, "fs"));
    desc.color_targets = vec![
        ColorTarget::new(Format::Rgba8Unorm),
        ColorTarget::new(Format::Rgba16Float),
        ColorTarget::new(Format::R32Uint),
    ];
    let pipeline = ready(&device, &library, PipelineDesc::Graphics(desc));
    let a = target(&device, 2, 2, Format::Rgba8Unorm);
    let b = target(&device, 2, 2, Format::Rgba16Float);
    let c = target(&device, 2, 2, Format::R32Uint);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.mrt".into(),
            color: vec![
                ColorAttachment::clear(a, [0.0; 4]),
                ColorAttachment::clear(b, [0.0; 4]),
                ColorAttachment::clear(c, [0.0; 4]),
            ],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
    });
    assert_eq!(device.read_texture_rgba8(a).unwrap()[..4], [255, 0, 0, 255]);
    assert_eq!(
        device.read_texture(b, 0, 0).unwrap().texel(1, 1),
        Some([0.25, 0.5, 0.75, 1.0])
    );
    assert_eq!(
        device.read_texture(c, 0, 0).unwrap().to_u32().unwrap(),
        [7; 4]
    );
}

const INSTANCED: &str = r#"
struct Out { @builtin(position) clip: vec4<f32>, @location(0) color: vec4<f32> }
@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>, @location(2) dx: f32) -> Out {
    var out: Out;
    out.clip = vec4<f32>(pos.x + dx, pos.y, 0.5, 1.0);
    out.color = color;
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.color; }
"#;

#[test]
fn instance_step_buffers_advance_per_instance() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let mut desc = GraphicsPipelineDesc::new("cts.instanced", library.stage(INSTANCED, "vs"));
    desc.fragment = Some(library.stage(INSTANCED, "fs"));
    desc.vertex_buffers = vec![
        VertexBufferLayout {
            stride: 8,
            step: VertexStepMode::Vertex,
            attributes: vec![VertexAttribute {
                location: 0,
                format: VertexFormat::Float32x2,
                offset: 0,
            }],
        },
        VertexBufferLayout {
            stride: 8,
            step: VertexStepMode::Instance,
            attributes: vec![
                VertexAttribute {
                    location: 1,
                    format: VertexFormat::Unorm8x4,
                    offset: 0,
                },
                VertexAttribute {
                    location: 2,
                    format: VertexFormat::Float32,
                    offset: 4,
                },
            ],
        },
    ];
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    let pipeline = ready(&device, &library, PipelineDesc::Graphics(desc));
    // The left half of the screen as two triangles.
    let quad = f32_bytes(&[
        -1.0, -1.0, 0.0, -1.0, -1.0, 1.0, -1.0, 1.0, 0.0, -1.0, 0.0, 1.0,
    ]);
    let vertices = init(&device, BufferUsage::VERTEX, &quad);
    let mut instances = Vec::new();
    instances.extend([255u8, 0, 0, 255]);
    instances.extend(0.0f32.to_le_bytes());
    instances.extend([0u8, 255, 0, 255]);
    instances.extend(1.0f32.to_le_bytes());
    let instances = init(&device, BufferUsage::VERTEX, &instances);
    let target = target(&device, 4, 4, Format::Rgba8Unorm);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.instanced".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.set_vertex_buffer(0, vertices, 0);
        encoder.set_vertex_buffer(1, instances, 0);
        encoder.draw(6, 2, 0, 0);
        encoder.end_render_pass();
    });
    let rgba = device.read_texture_rgba8(target).unwrap();
    for y in 0..4 {
        assert_eq!(pixel(&rgba, 4, 0, y), [255, 0, 0, 255]);
        assert_eq!(pixel(&rgba, 4, 3, y), [0, 255, 0, 255]);
    }
}

#[test]
fn half_float_and_offset_vertex_buffers() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let source = r#"
struct Out { @builtin(position) clip: vec4<f32>, @location(0) color: vec4<f32> }
@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) color: vec4<u32>) -> Out {
    var out: Out;
    out.clip = vec4<f32>(pos, 0.5, 1.0);
    out.color = vec4<f32>(color) / 255.0;
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.color; }
"#;
    let mut desc = GraphicsPipelineDesc::new("cts.half", library.stage(source, "vs"));
    desc.fragment = Some(library.stage(source, "fs"));
    desc.vertex_buffers = vec![VertexBufferLayout {
        stride: 8,
        step: VertexStepMode::Vertex,
        attributes: vec![
            VertexAttribute {
                location: 0,
                format: VertexFormat::Float16x2,
                offset: 0,
            },
            VertexAttribute {
                location: 1,
                format: VertexFormat::Uint8x4,
                offset: 4,
            },
        ],
    }];
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    let pipeline = ready(&device, &library, PipelineDesc::Graphics(desc));
    let mut bytes = vec![0xcd; 16]; // skipped by the bind offset
    for [x, y] in CCW {
        bytes.extend(f32_to_f16(x).to_le_bytes());
        bytes.extend(f32_to_f16(y).to_le_bytes());
        bytes.extend([0u8, 51, 255, 255]);
    }
    let vertices = init(&device, BufferUsage::VERTEX, &bytes);
    let target = target(&device, 4, 4, Format::Rgba8Unorm);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.half".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(pipeline);
        encoder.set_vertex_buffer(0, vertices, 16);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
    });
    let rgba = device.read_texture_rgba8(target).unwrap();
    assert!(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 51, 255, 255]),
        "{:?}",
        &rgba[..8]
    );
}
