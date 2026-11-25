//! RHI-32: recording allocates nothing of the RHI's own once frames repeat.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts. Each frame records the same command list: a compute
//! pass, barriers, and render passes on a mip and a layer of a texture with depth, binding
//! pipelines, groups, vertex and index buffers and drawing directly and indirectly. What
//! `wgpu` allocates for each pass is its own (a new pass object with fresh command lists), so
//! the checks are the ones the RHI answers for:
//! - every steady frame allocates the same number of times while recording;
//! - barriers and breadcrumbs allocate nothing at all;
//! - recording twice the commands into each pass adds no allocation per command: only the
//!   doubling of `wgpu`'s per-pass command lists (before RHI-32 every indirect draw copied its
//!   buffer's description, label and all).

use euc_memory::CountingAllocator;
use euc_rhi::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const SHADER: &str = r#"
@group(0) @binding(0) var<storage, read_write> values: array<u32>;
struct Out { @builtin(position) clip: vec4<f32> }
@vertex fn vs(@location(0) pos: vec2<f32>) -> Out {
    var out: Out;
    out.clip = vec4<f32>(pos, 0.5, 1.0);
    return out;
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 0.5, 0.25, 1.0); }
@compute @workgroup_size(64) fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < arrayLength(&values)) { values[id.x] = id.x; }
}
"#;

struct Scene {
    color: Texture,
    depth: Texture,
    vertices: Buffer,
    indices: Buffer,
    args: Buffer,
    count: Buffer,
    values: Buffer,
    group: BindGroup,
    draw: PipelineHandle,
    fill: PipelineHandle,
}

fn scene(device: &Device) -> Scene {
    let library = ShaderLibrary::new();
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "values",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ))
        .unwrap();
    let mut draw = GraphicsPipelineDesc::new("draw", library.stage(SHADER, "vs"));
    draw.fragment = Some(library.stage(SHADER, "fs"));
    draw.vertex_buffers = vec![VertexBufferLayout {
        stride: 8,
        step: VertexStepMode::Vertex,
        attributes: vec![VertexAttribute {
            location: 0,
            format: VertexFormat::Float32x2,
            offset: 0,
        }],
    }];
    draw.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    draw.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
    let cache = device.pipeline_cache();
    let draw = cache.get_or_create_blocking(&PipelineDesc::Graphics(draw), &library);
    let fill = cache.get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "fill".into(),
            shader: library.stage(SHADER, "fill"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    assert_eq!(
        cache.status(draw),
        PipelineStatus::Ready,
        "{:?}",
        cache.error(draw)
    );
    assert_eq!(
        cache.status(fill),
        PipelineStatus::Ready,
        "{:?}",
        cache.error(fill)
    );
    let texture = |label: &str, format, usage| {
        device
            .create_texture(
                &TextureDesc::d2(label, 32, 32, format, usage)
                    .with_mips(2)
                    .with_layers(2),
            )
            .unwrap()
    };
    let color = texture(
        "color",
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
    );
    let depth = texture("depth", Format::Depth32Float, TextureUsage::DEPTH_STENCIL);
    let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let vertices: Vec<u32> = [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0]
        .iter()
        .map(|f| f.to_bits())
        .collect();
    let vertices = device
        .create_buffer_init(
            &BufferDesc::new("vertices", 24, BufferUsage::VERTEX),
            &bytes(&vertices),
        )
        .unwrap();
    let indices = device
        .create_buffer_init(
            &BufferDesc::new("indices", 12, BufferUsage::INDEX),
            &bytes(&[0, 1, 2]),
        )
        .unwrap();
    // One indexed draw of one instance, and a count of 1.
    let args = device
        .create_buffer_init(
            &BufferDesc::new("args", 20, BufferUsage::INDIRECT),
            &bytes(&[3, 1, 0, 0, 0]),
        )
        .unwrap();
    let count = device
        .create_buffer_init(
            &BufferDesc::new("count", 4, BufferUsage::INDIRECT),
            &bytes(&[1]),
        )
        .unwrap();
    let values = device
        .create_buffer(&BufferDesc::new(
            "values",
            256,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "values",
            layout,
            vec![BindingResource::buffer(values)],
        ))
        .unwrap();
    Scene {
        color,
        depth,
        vertices,
        indices,
        args,
        count,
        values,
        group,
        draw,
        fill,
    }
}

/// Allocations of one frame's recording, and of its barrier and breadcrumb calls alone.
struct Counts {
    recording: u64,
    barriers_and_breadcrumbs: u64,
}

fn frame(device: &Device, s: &Scene, draws: u32) -> Counts {
    let mut encoder = device.encoder_labeled(QueueKind::Graphics, "record_alloc");
    let start = allocations();
    let mut quiet = 0;
    let mut quietly = |encoder: &mut CommandEncoder, f: &dyn Fn(&mut CommandEncoder)| {
        let before = allocations();
        f(encoder);
        quiet += allocations() - before;
    };
    quietly(&mut encoder, &|e| e.breadcrumb("uploads"));
    encoder.begin_compute_pass(&ComputePassDesc {
        label: "fill".into(),
        timestamps: None,
    });
    encoder.set_pipeline(s.fill);
    encoder.set_bind_group(0, s.group);
    for _ in 0..draws {
        encoder.dispatch(1, 1, 1);
    }
    encoder.end_compute_pass();
    let targets = [(0, 0), (1, 1)];
    for (mip, layer) in targets {
        let range = SubresourceRange {
            base_mip: mip,
            mip_count: Some(1),
            base_layer: layer,
            layer_count: Some(1),
        };
        let barriers = [
            Barrier::Texture {
                texture: s.color,
                range,
                before: TextureState::Undefined,
                after: TextureState::ColorTarget,
                queue_transfer: None,
                split: SplitPhase::Full,
            },
            Barrier::Texture {
                texture: s.depth,
                range,
                before: TextureState::Undefined,
                after: TextureState::DepthWrite,
                queue_transfer: None,
                split: SplitPhase::Full,
            },
            Barrier::Buffer {
                buffer: s.values,
                before: AccessScope::SHADER_WRITE,
                after: AccessScope::SHADER_READ,
                queue_transfer: None,
            },
        ];
        quietly(&mut encoder, &|e| e.barriers(&barriers));
        let pass = RenderPassDesc {
            label: "draw".into(),
            color: vec![ColorAttachment::clear(
                ViewRef::Mip {
                    texture: s.color,
                    mip,
                    layer,
                },
                [0.0, 0.0, 0.0, 1.0],
            )],
            depth: Some(DepthAttachment::clear(
                ViewRef::Mip {
                    texture: s.depth,
                    mip,
                    layer,
                },
                0.0,
            )),
            timestamps: None,
        };
        encoder.begin_render_pass(&pass);
        for _ in 0..draws {
            encoder.set_pipeline(s.draw);
            encoder.set_vertex_buffer(0, s.vertices, 0);
            encoder.set_index_buffer(s.indices, 0, IndexFormat::U32);
            encoder.draw_indexed(3, 1, 0, 0, 0);
            encoder.draw_indexed_indirect(s.args, 0);
            encoder.draw_indexed_indirect_count(s.args, 0, s.count, 0, 1);
        }
        encoder.end_render_pass();
    }
    let recording = allocations() - start;
    let list = encoder.finish();
    assert_eq!(list.stats().skipped, 0, "every draw recorded");
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    device.wait_idle().unwrap();
    Counts {
        recording,
        barriers_and_breadcrumbs: quiet,
    }
}

fn main() {
    let Some(device) = Device::headless_for_test() else {
        println!("record_alloc: no adapter, skipped");
        return;
    };
    let s = scene(&device);
    const DRAWS: u32 = 64;
    for _ in 0..8 {
        frame(&device, &s, DRAWS);
        frame(&device, &s, DRAWS * 2);
    }
    let steady: Vec<u64> = (0..16)
        .map(|_| frame(&device, &s, DRAWS).recording)
        .collect();
    let doubled = frame(&device, &s, DRAWS * 2).recording;
    let quiet = frame(&device, &s, DRAWS).barriers_and_breadcrumbs;
    let errors = device.take_validation_errors();
    println!(
        "record_alloc: {} allocations recording a frame of 3 passes with {DRAWS} commands of \
         each kind, {doubled} with twice as many",
        steady[0]
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        steady.iter().all(|&n| n == steady[0]),
        "every steady frame allocates alike: {steady:?}"
    );
    assert_eq!(quiet, 0, "barriers and breadcrumbs allocate nothing");
    // Doubling the commands doubles each pass's `wgpu` command lists (the commands and, for a
    // render pass, nothing else that grows per command) about once: at most two growths a pass.
    let passes = 1 + 2;
    assert!(
        doubled - steady[0] <= 2 * passes,
        "{} more allocations for {} more commands: the RHI allocates per command",
        doubled - steady[0],
        DRAWS * (1 + 2 * 6)
    );
}
