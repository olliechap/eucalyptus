//! Command encoding: encoder stats, load and clear ops, viewports and scissors, draw
//! parameters (direct, indexed, indirect, multi-draw and count), dispatches (direct, 3D and
//! indirect), markers, submission order across lists and threads, and the `wgpu` interop calls.

use crate::target::*;
use crate::util::*;

needs! {
    commands;
    #[test]
    fn render_pass_helpers_build_the_expected_attachments() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let clear = ColorAttachment::clear(texture, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(clear.target, ViewRef::Texture(texture));
        assert_eq!(clear.resolve, None);
        assert_eq!(clear.load, LoadOp::Clear([0.1, 0.2, 0.3, 0.4]));
        assert_eq!(clear.store, StoreOp::Store);
        assert_eq!(ColorAttachment::load(texture).load, LoadOp::Load);
        let depth = DepthAttachment::clear(texture, 0.5);
        assert_eq!(
            (depth.load, depth.store, depth.stencil, depth.read_only),
            (LoadOp::Clear(0.5), StoreOp::Store, None, false)
        );
        assert_eq!(DepthAttachment::load(texture).load, LoadOp::Load);
        let pass = ComputePassDesc::new("cts.pass");
        assert_eq!((&*pass.label, pass.timestamps), ("cts.pass", None));
        let region = TextureRegion::full(5, 3);
        assert_eq!(
            (region.mip, region.origin, region.extent, region.aspect),
            (0, [0, 0, 0], [5, 3, 1], TextureAspect::All)
        );
    }
}

needs! {
    commands;
    #[test]
    fn encoder_stats_count_what_was_recorded() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let points = points_pipeline(&device, &library);
        let fill = compute(
            &device,
            &library,
            "@compute @workgroup_size(1) fn main() {}",
            Vec::new(),
        );
        let target = target(&device, 8, 8, Format::Rgba8Unorm);
        let (a, b) = (storage(&device, 16), storage(&device, 16));
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_buffer(a, 0, b, 0, 16);
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.stats".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(points);
        encoder.draw(1, 1, 0, 0);
        encoder.draw(2, 1, 0, 0);
        encoder.end_render_pass();
        for _ in 0..2 {
            encoder.begin_compute_pass(&ComputePassDesc::new("cts.stats"));
            encoder.set_pipeline(fill);
            encoder.dispatch(1, 1, 1);
            encoder.end_compute_pass();
        }
        encoder.barriers(&[Barrier::Global {
            before: AccessScope::SHADER_WRITE,
            after: AccessScope::COPY_SRC,
        }]);
        encoder.copy_buffer(b, 0, a, 0, 16);
        let mid = encoder.stats();
        let list = encoder.finish();
        let stats = list.stats();
        assert_eq!(stats, mid);
        assert_eq!(
            (
                stats.render_passes,
                stats.compute_passes,
                stats.draws,
                stats.dispatches,
                stats.copies,
                stats.barriers
            ),
            (1, 2, 2, 2, 2, 1)
        );
        assert_eq!((stats.skipped, stats.validation_errors), (0, 0));
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
        no_errors(&device);
    }
}

needs! {
    commands;
    #[test]
    fn list_stats_count_its_validation_errors() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.draw(1, 1, 0, 0);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
        let list = encoder.finish();
        assert_eq!(list.stats().validation_errors, 3);
        assert_eq!(device.take_validation_errors().len(), 3);
    }
}

needs! {
    commands;
    #[test]
    fn load_keeps_and_clear_replaces() {
        let Some(device) = device() else { return };
        let texture = target(&device, 4, 4, Format::Rgba8Unorm);
        clear(&device, texture, [1.0, 0.0, 0.0, 1.0]);
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.load".into(),
                color: vec![ColorAttachment::load(texture)],
                ..RenderPassDesc::default()
            });
            encoder.end_render_pass();
        });
        assert_eq!(
            device.read_texture_rgba8(texture).unwrap(),
            [255, 0, 0, 255].repeat(16)
        );
        clear(&device, texture, [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(
            device.read_texture_rgba8(texture).unwrap(),
            [0, 0, 255, 0].repeat(16)
        );
    }
}

needs! {
    commands;
    #[test]
    fn passes_in_one_list_run_in_order() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let snapshot = target(&device, 2, 2, Format::Rgba8Unorm);
        submit(&device, |encoder| {
            for color in [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]] {
                encoder.begin_render_pass(&RenderPassDesc {
                    label: "cts.order".into(),
                    color: vec![ColorAttachment::clear(texture, color)],
                    ..RenderPassDesc::default()
                });
                encoder.end_render_pass();
                if color[0] == 1.0 {
                    encoder.copy_texture(
                        texture,
                        &TextureRegion::full(2, 2),
                        snapshot,
                        &TextureRegion::full(2, 2),
                    );
                }
            }
        });
        assert_eq!(
            device.read_texture_rgba8(snapshot).unwrap()[..4],
            [255, 0, 0, 255]
        );
        assert_eq!(
            device.read_texture_rgba8(texture).unwrap()[..4],
            [0, 255, 0, 255]
        );
    }
}

needs! {
    commands;
    #[test]
    fn viewports_place_the_draw() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let pipeline = ready(
            &device,
            &library,
            PipelineDesc::Graphics(fullscreen_desc(&library, [1.0; 4], 0.5, Format::Rgba8Unorm)),
        );
        let texture = target(&device, 8, 8, Format::Rgba8Unorm);
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.viewport".into(),
                color: vec![ColorAttachment::clear(texture, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            encoder.set_pipeline(pipeline);
            encoder.set_viewport(4.0, 0.0, 4.0, 2.0);
            encoder.draw(3, 1, 0, 0);
            encoder.end_render_pass();
        });
        let rgba = device.read_texture_rgba8(texture).unwrap();
        for (x, y) in grid(0..8, 0..8) {
            let inside = x >= 4 && y < 2;
            assert_eq!(pixel(&rgba, 8, x, y)[0] == 255, inside, "({x}, {y})");
        }
    }
}

needs! {
    commands;
    #[test]
    fn scissors_clip_the_draw() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let pipeline = ready(
            &device,
            &library,
            PipelineDesc::Graphics(fullscreen_desc(&library, [1.0; 4], 0.5, Format::Rgba8Unorm)),
        );
        let texture = target(&device, 8, 8, Format::Rgba8Unorm);
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.scissor".into(),
                color: vec![ColorAttachment::clear(texture, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            encoder.set_pipeline(pipeline);
            encoder.set_scissor(1, 5, 3, 2);
            encoder.draw(3, 1, 0, 0);
            encoder.end_render_pass();
        });
        let rgba = device.read_texture_rgba8(texture).unwrap();
        for (x, y) in grid(0..8, 0..8) {
            let inside = (1..4).contains(&x) && (5..7).contains(&y);
            assert_eq!(pixel(&rgba, 8, x, y)[0] == 255, inside, "({x}, {y})");
        }
    }
}

needs! {
    commands;
    #[test]
    fn draw_takes_counts_and_firsts() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let lit = lit_points(&device, &library, |encoder| encoder.draw(3, 2, 1, 4));
        assert_eq!(lit, grid(1..4, 4..6));
    }
}

needs! {
    commands;
    #[test]
    fn zero_counts_draw_nothing() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let lit = lit_points(&device, &library, |encoder| {
            encoder.draw(0, 3, 0, 0);
            encoder.draw(3, 0, 0, 0);
        });
        assert!(lit.is_empty(), "{lit:?}");
    }
}

needs! {
    commands;
    #[test]
    fn draw_indexed_reads_indices_with_base_vertex() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u32_bytes(&[9, 9, 0, 2, 4, 9]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed(3, 1, 2, 1, 3);
        });
        assert_eq!(lit, [(1, 3), (3, 3), (5, 3)]);
    }
}

needs! {
    commands;
    #[test]
    fn sixteen_bit_indices_and_index_offsets() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u16_bytes(&[7, 7, 6, 0, 7, 7]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 4, IndexFormat::U16);
            encoder.draw_indexed(2, 2, 0, 0, 0);
        });
        assert_eq!(lit, [(0, 0), (6, 0), (0, 1), (6, 1)]);
    }
}

needs! {
    commands;
    #[test]
    fn draw_indirect_reads_its_arguments() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        // At offset 16: 2 vertices from 5, 3 instances from 0.
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &u32_bytes(&[9, 9, 9, 9, 2, 3, 5, 0]),
        );
        let lit = lit_points(&device, &library, |encoder| encoder.draw_indirect(args, 16));
        assert_eq!(lit, grid(5..7, 0..3));
    }
}

needs! {
    commands;
    #[test]
    fn draw_indexed_indirect_reads_its_arguments() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u32_bytes(&[0, 1, 2, 3]));
        // index_count 2, instance_count 1, first_index 1, base_vertex 3, first_instance 0.
        let args = init(&device, BufferUsage::INDIRECT, &u32_bytes(&[2, 1, 1, 3, 0]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect(args, 0);
        });
        assert_eq!(lit, [(4, 0), (5, 0)]);
    }
}

needs! {
    commands;
    #[test]
    fn negative_base_vertices_subtract() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u32_bytes(&[5, 7]));
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &i32_bytes(&[2, 1, 0, -4, 0]),
        );
        let direct = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed(2, 1, 0, -4, 0);
        });
        let indirect = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect(args, 0);
        });
        assert_eq!(direct, [(1, 0), (3, 0)]);
        assert_eq!(indirect, direct);
    }
}

needs! {
    commands;
    #[test]
    fn indirect_first_instance_where_supported() {
        let Some(device) = device() else { return };
        if !device.caps().indirect_first_instance {
            return;
        }
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u32_bytes(&[2]));
        let args = init(&device, BufferUsage::INDIRECT, &u32_bytes(&[1, 2, 0, 0, 5]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect(args, 0);
        });
        assert_eq!(lit, [(2, 5), (2, 6)]);
    }
}

needs! {
    commands;
    #[test]
    fn multi_draw_runs_every_packed_draw() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(
            &device,
            BufferUsage::INDEX,
            &u32_bytes(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        // Three draws: one point at x 1, two at x 4 and 5, one at x 7; row 0.
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &u32_bytes(&[1, 1, 1, 0, 0, 2, 1, 4, 0, 0, 1, 1, 7, 0, 0]),
        );
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.multi_draw_indexed_indirect(args, 0, 3);
        });
        assert_eq!(lit, [(1, 0), (4, 0), (5, 0), (7, 0)]);
    }
}

needs! {
    commands;
    #[test]
    fn indirect_count_draws_at_most_the_gpu_count() {
        let Some(device) = device() else { return };
        if !device.caps().multi_draw_indirect_count {
            return;
        }
        let library = ShaderLibrary::new();
        let indices = init(
            &device,
            BufferUsage::INDEX,
            &u32_bytes(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        // Three live draws in the arguments, but the count buffer says two.
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &u32_bytes(&[1, 1, 0, 0, 0, 1, 1, 2, 0, 0, 1, 1, 4, 0, 0]),
        );
        let count = init(&device, BufferUsage::INDIRECT, &u32_bytes(&[0, 2]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect_count(args, 0, count, 4, 3);
        });
        assert_eq!(lit, [(0, 0), (2, 0)]);
    }
}

needs! {
    commands;
    #[test]
    fn indirect_count_never_exceeds_max() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(
            &device,
            BufferUsage::INDEX,
            &u32_bytes(&[0, 1, 2, 3, 4, 5, 6, 7]),
        );
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &u32_bytes(&[1, 1, 0, 0, 0, 1, 1, 2, 0, 0, 1, 1, 4, 0, 0]),
        );
        let count = init(&device, BufferUsage::INDIRECT, &u32_bytes(&[9]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect_count(args, 0, count, 0, 2);
        });
        assert_eq!(lit, [(0, 0), (2, 0)]);
    }
}

needs! {
    commands;
    #[test]
    fn indirect_count_with_zero_instance_slots_draws_the_live_ones() {
        // Without the count cap every slot is drawn, so unused slots carry zero instances.
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let indices = init(&device, BufferUsage::INDEX, &u32_bytes(&[0, 1, 2, 3]));
        let args = init(
            &device,
            BufferUsage::INDIRECT,
            &u32_bytes(&[1, 1, 3, 0, 0, 1, 0, 1, 0, 0]),
        );
        let count = init(&device, BufferUsage::INDIRECT, &u32_bytes(&[1]));
        let lit = lit_points(&device, &library, |encoder| {
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw_indexed_indirect_count(args, 0, count, 0, 2);
        });
        assert_eq!(lit, [(3, 0)]);
    }
}

const IDS: &str = r#"
@group(0) @binding(0) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(2, 2, 1) fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) n: vec3<u32>) {
    let width = n.x * 2u;
    let height = n.y * 2u;
    let at = id.x + id.y * width + id.z * width * height;
    out[at] = 1000u * id.z + 100u * id.y + id.x + 1u;
}"#;

fn ids_setup(
    device: &Device,
    library: &ShaderLibrary,
    words: u64,
) -> (PipelineHandle, BindGroup, Buffer) {
    let layout = layout(device, &[BindingType::STORAGE_RW]);
    let pipeline = compute(device, library, IDS, vec![layout]);
    let out = storage(device, words * 4);
    let group = group(device, layout, vec![BindingResource::buffer(out)]);
    (pipeline, group, out)
}

fn expected_ids(groups: [u32; 3]) -> Vec<u32> {
    let (w, h, d) = (groups[0] * 2, groups[1] * 2, groups[2]);
    let mut out = Vec::new();
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                out.push(1000 * z + 100 * y + x + 1);
            }
        }
    }
    out
}

#[test]
fn dispatch_covers_three_dimensions() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let groups = [3, 2, 2];
    let n = 6 * 4 * 2;
    let (pipeline, group, out) = ids_setup(&device, &library, n);
    dispatch(&device, pipeline, &[group], groups);
    assert_eq!(read_words(&device, out, n), expected_ids(groups));
}

#[test]
fn dispatch_indirect_reads_group_counts_at_an_offset() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let groups = [2, 3, 1];
    let n = 4 * 6;
    let (pipeline, group, out) = ids_setup(&device, &library, n);
    let args = init(
        &device,
        BufferUsage::INDIRECT,
        &u32_bytes(&[99, 99, 99, 2, 3, 1]),
    );
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.indirect"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch_indirect(args, 12);
        encoder.end_compute_pass();
    });
    assert_eq!(read_words(&device, out, n), expected_ids(groups));
}

#[test]
fn indirect_arguments_written_by_the_gpu_drive_a_dispatch() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let args = buffer(
        &device,
        12,
        BufferUsage::INDIRECT | BufferUsage::STORAGE | BufferUsage::COPY_DST,
    );
    let args_layout = layout(&device, &[BindingType::STORAGE_RW]);
    let writer = compute(
        &device,
        &library,
        "@group(0) @binding(0) var<storage, read_write> a: array<u32>;\n@compute @workgroup_size(1) fn main() { a[0] = 3u; a[1] = 1u; a[2] = 1u; }",
        vec![args_layout],
    );
    let args_group = group(&device, args_layout, vec![BindingResource::buffer(args)]);
    let (pipeline, group, out) = ids_setup(&device, &library, 12);
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.write_args"));
        encoder.set_pipeline(writer);
        encoder.set_bind_group(0, args_group);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.use_args"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch_indirect(args, 0);
        encoder.end_compute_pass();
    });
    assert_eq!(read_words(&device, out, 12), expected_ids([3, 1, 1]));
}

#[test]
fn compute_passes_see_earlier_passes_writes() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let double = compute(
        &device,
        &library,
        "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(1) fn main() { v[0] = v[0] * 2u + 1u; }",
        vec![layout],
    );
    let value = storage(&device, 4);
    let group = group(&device, layout, vec![BindingResource::buffer(value)]);
    submit(&device, |encoder| {
        for _ in 0..5 {
            encoder.begin_compute_pass(&ComputePassDesc::new("cts.chain"));
            encoder.set_pipeline(double);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1);
            encoder.end_compute_pass();
        }
    });
    assert_eq!(read_words(&device, value, 1), [31]);
}

needs! {
    commands;
    #[test]
    fn balanced_markers_are_fine() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        submit(&device, |encoder| {
            encoder.begin_marker("cts.outer");
            encoder.insert_marker("cts.point");
            encoder.begin_marker("cts.inner");
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.marked".into(),
                color: vec![ColorAttachment::clear(texture, [0.0; 4])],
                ..RenderPassDesc::default()
            });
            encoder.end_render_pass();
            encoder.end_marker();
            encoder.end_marker();
        });
        no_errors(&device);
    }
}

needs! {
    commands;
    #[test]
    fn open_markers_at_finish_are_reported() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_marker("cts.a");
        encoder.begin_marker("cts.b");
        let list = encoder.finish();
        assert_eq!(error_kinds(&device).len(), 2, "one per open marker");
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
    }
}

needs! {
    commands;
    #[test]
    fn an_open_pass_at_finish_is_ended_and_reported() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.open".into(),
            color: vec![ColorAttachment::clear(texture, [0.0, 1.0, 0.0, 1.0])],
            ..RenderPassDesc::default()
        });
        let list = encoder.finish();
        assert_eq!(error_kinds(&device).len(), 1);
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
        assert_eq!(
            device.read_texture_rgba8(texture).unwrap()[..4],
            [0, 255, 0, 255],
            "the pass ran"
        );
    }
}

needs! {
    commands;
    #[test]
    fn wrong_encoder_states_are_reported() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let pass = RenderPassDesc {
            label: "cts.state".into(),
            color: vec![ColorAttachment::clear(texture, [0.0; 4])],
            ..RenderPassDesc::default()
        };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.end_render_pass();
        encoder.end_compute_pass();
        encoder.dispatch(1, 1, 1);
        encoder.begin_render_pass(&pass);
        encoder.dispatch(1, 1, 1);
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.nested"));
        encoder.end_render_pass();
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.compute"));
        encoder.draw(1, 1, 0, 0);
        encoder.begin_render_pass(&pass);
        encoder.end_compute_pass();
        let list = encoder.finish();
        let kinds = error_kinds(&device);
        assert!(kinds.len() >= 7, "one per misplaced call: {kinds:?}");
        assert!(
            kinds.iter().all(|k| *k == ValidationKind::EncoderState),
            "{kinds:?}"
        );
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
    }
}

#[test]
fn submission_order_sets_execution_order() {
    let Some(device) = device() else { return };
    let buffer = storage(&device, 4);
    let record = |value: u32| {
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.update_buffer(buffer, 0, &value.to_le_bytes());
        encoder.finish()
    };
    let (one, two) = (record(1), record(2));
    device
        .queue(QueueKind::Graphics)
        .submit(vec![two, one], &[], &[])
        .unwrap();
    assert_eq!(read_words(&device, buffer, 1), [1]);
    let (one, two) = (record(1), record(2));
    device
        .queue(QueueKind::Graphics)
        .submit(vec![one, two], &[], &[])
        .unwrap();
    assert_eq!(read_words(&device, buffer, 1), [2]);
}

#[test]
fn lists_recorded_on_threads_submit_together() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = compute(
        &device,
        &library,
        "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(16) fn main(@builtin(global_invocation_id) id: vec3<u32>) { v[id.x] = v[id.x] + id.x + 1u; }",
        vec![layout],
    );
    let buffers: Vec<Buffer> = (0..4).map(|_| storage(&device, 64)).collect();
    let lists: Vec<CommandList> = std::thread::scope(|scope| {
        let joins: Vec<_> = buffers
            .iter()
            .map(|buffer| {
                let device = &device;
                scope.spawn(move || {
                    let group = group(device, layout, vec![BindingResource::buffer(*buffer)]);
                    let mut encoder = device.encoder(QueueKind::Graphics);
                    encoder.begin_compute_pass(&ComputePassDesc::new("cts.thread"));
                    encoder.set_pipeline(pipeline);
                    encoder.set_bind_group(0, group);
                    encoder.dispatch(1, 1, 1);
                    encoder.end_compute_pass();
                    encoder.finish()
                })
            })
            .collect();
        joins.into_iter().map(|j| j.join().unwrap()).collect()
    });
    device
        .queue(QueueKind::Graphics)
        .submit(lists, &[], &[])
        .unwrap();
    for buffer in buffers {
        assert_eq!(
            read_words(&device, buffer, 16),
            (1..=16).collect::<Vec<u32>>()
        );
    }
    no_errors(&device);
}

#[test]
fn copy_and_compute_queues_run_their_lists() {
    let Some(device) = device() else { return };
    let src = init(&device, RW, &[6; 32]);
    let dst = storage(&device, 32);
    let mut copy = device.encoder(QueueKind::Copy);
    copy.copy_buffer(src, 0, dst, 0, 16);
    device
        .queue(QueueKind::Copy)
        .submit(vec![copy.finish()], &[], &[])
        .unwrap();
    let mut compute = device.encoder(QueueKind::AsyncCompute);
    compute.copy_buffer(src, 16, dst, 16, 16);
    device
        .queue(QueueKind::AsyncCompute)
        .submit(vec![compute.finish()], &[], &[])
        .unwrap();
    assert_eq!(device.read_buffer(dst, 0, 32).unwrap(), vec![6; 32]);
}

wgpu_only! {
    #[test]
    fn wgpu_render_pass_interop_runs_only_inside_a_pass() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut outside = false;
        encoder.with_wgpu_render_pass(|_| outside = true);
        assert!(!outside, "nothing to run on outside a pass");
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.interop".into(),
            color: vec![ColorAttachment::clear(texture, [0.0; 4])],
            ..RenderPassDesc::default()
        });
        let mut inside = false;
        encoder.with_wgpu_render_pass(|_| inside = true);
        encoder.end_render_pass();
        assert!(inside);
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
    }
}

wgpu_only! {
    #[test]
    fn lists_submit_through_wgpu_on_the_device_timeline() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let before = device.submitted_serial();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.wgpu".into(),
            color: vec![ColorAttachment::clear(texture, [1.0, 0.0, 1.0, 1.0])],
            ..RenderPassDesc::default()
        });
        encoder.end_render_pass();
        let serial = device.submit_wgpu(vec![encoder.finish().into_wgpu()]);
        assert!(serial > before);
        assert!(device.submitted_serial() >= serial);
        assert_eq!(
            device.read_texture_rgba8(texture).unwrap()[..4],
            [255, 0, 255, 255]
        );
    }
}

#[test]
fn bad_buffer_copies_are_skipped_and_the_rest_of_the_submit_runs() {
    let Some(device) = device() else {
        return;
    };
    let a = init(&device, RW, &[7; 64]);
    let b = init(&device, RW, &[9; 64]);
    let no_copy = init(&device, BufferUsage::STORAGE, &[1; 64]);
    let errors = errors_during(&device, || {
        submit(&device, |encoder| {
            encoder.clear_buffer(a, 2, Some(8)); // unaligned
            encoder.clear_buffer(a, 0, Some(68)); // past the end
            encoder.clear_buffer(a, 80, None); // offset past the end
            encoder.copy_buffer(a, 60, b, 0, 8); // source past the end
            encoder.copy_buffer(a, 0, b, 60, 8); // destination past the end
            encoder.copy_buffer(a, 1, b, 0, 4); // unaligned
            encoder.copy_buffer(a, 0, a, 32, 8); // within one buffer
            encoder.copy_buffer(no_copy, 0, b, 0, 4); // no COPY_SRC
            encoder.copy_buffer(a, 0, b, 0, 8); // fine
            encoder.clear_buffer(a, 60, None); // fine
        });
    });
    assert_eq!(errors, 8);
    assert!(error_kinds(&device)
        .iter()
        .all(|k| *k == ValidationKind::EncoderState));
    let a = device.read_buffer(a, 0, 64).unwrap();
    let b = device.read_buffer(b, 0, 64).unwrap();
    assert_eq!(&a[..60], &[7; 60]);
    assert_eq!(&a[60..], &[0; 4]);
    assert_eq!(&b[..8], &[7; 8]);
    assert_eq!(&b[8..], &[9; 56]);
}

#[test]
fn copies_within_one_buffer_are_refused() {
    let Some(device) = device() else {
        return;
    };
    let a = init(
        &device,
        RW,
        &u32_bytes(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
    );
    let marker = init(&device, RW, &[5; 16]);
    let errors = errors_during(&device, || {
        submit(&device, |encoder| encoder.copy_buffer(a, 0, a, 32, 16));
    });
    assert_eq!(errors, 1);
    assert_eq!(error_kinds(&device), [ValidationKind::EncoderState]);
    assert_eq!(
        read_words(&device, a, 12),
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
    );
    assert_eq!(device.read_buffer(marker, 0, 16).unwrap(), [5; 16]);
}
