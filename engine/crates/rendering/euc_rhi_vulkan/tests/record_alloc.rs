//! RHI-32's rule on the Vulkan backend (RHI-12b): recording a steady frame allocates nothing.
//!
//! As `euc_rhi`'s own `record_alloc`, whose frame this records: its own test binary without
//! libtest's harness, so nothing else allocates while the counting allocator counts. Here no
//! `wgpu` is under the RHI, so the whole of it is held to 0: opening the encoder, its passes on
//! a mip and a layer of a texture with depth, barriers, markers, groups, push constants, dispatches
//! and every kind of draw, each pass timed and marked (RHI-12c), and finishing the list.

use euc_memory::CountingAllocator;
use euc_rhi::*;
use euc_rhi_vulkan::{Device, Instance};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

const SHADER: &str = r#"
struct Out { @builtin(position) clip: vec4<f32> }
@vertex fn vs(@location(0) pos: vec2<f32>) -> Out {
    var out: Out;
    out.clip = vec4<f32>(pos, 0.5, 1.0);
    return out;
}
@group(0) @binding(0) var<storage, read> tints: array<vec4<f32>>;
struct Push { tint: u32 }
var<immediate> push: Push;
@fragment fn fs() -> @location(0) vec4<f32> { return tints[push.tint]; }
"#;

const FILL: &str = r#"
@group(0) @binding(0) var<storage, read_write> values: array<u32>;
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
    drawn: BindGroup,
    draw: PipelineHandle,
    fill: PipelineHandle,
    times: TimestampPool,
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
    let tints_layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "tints",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::FRAGMENT,
                BindingType::STORAGE_READ,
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
    draw.layouts = vec![tints_layout];
    draw.push_constant_bytes = 4;
    draw.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    draw.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
    let cache = device.pipeline_cache();
    let draw = cache.get_or_create_blocking(&PipelineDesc::Graphics(draw), &library);
    let fill = cache.get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "fill".into(),
            shader: library.stage(FILL, "fill"),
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
    let tints = device
        .create_buffer_init(
            &BufferDesc::new("tints", 32, BufferUsage::STORAGE),
            &bytes(&[1.0f32.to_bits(); 8]),
        )
        .unwrap();
    let drawn = device
        .create_bind_group(&BindGroupDesc::sequential(
            "tints",
            tints_layout,
            vec![BindingResource::buffer(tints)],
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
        drawn,
        draw,
        fill,
        times: device.create_timestamp_pool(SLOTS).unwrap(),
    }
}

/// Allocations of recording one frame, from asking for the encoder to the finished list.
fn frame(device: &Device, s: &Scene, passes: &[(SubresourceRange, RenderPassDesc<'_>); 2]) -> u64 {
    let start = allocations();
    let mut encoder = device.encoder_labeled(QueueKind::Graphics, "record_alloc");
    encoder.begin_marker("frame");
    encoder.breadcrumb("copies");
    encoder.write_timestamp(s.times.at(0));
    encoder.begin_compute_pass(&ComputePassDesc {
        label: "fill".into(),
        timestamps: Some(PassTimestamps {
            begin: Some(s.times.at(1)),
            end: Some(s.times.at(2)),
        }),
    });
    encoder.set_pipeline(s.fill);
    encoder.set_bind_group(0, s.group);
    for _ in 0..DRAWS {
        encoder.dispatch(1, 1, 1);
    }
    encoder.end_compute_pass();
    for (range, pass) in passes {
        let to = |texture, after| Barrier::Texture {
            texture,
            range: *range,
            before: TextureState::Undefined,
            after,
            queue_transfer: None,
            split: SplitPhase::Full,
        };
        encoder.barriers(&[
            to(s.color, TextureState::ColorTarget),
            to(s.depth, TextureState::DepthWrite),
            Barrier::Buffer {
                buffer: s.values,
                before: AccessScope::SHADER_WRITE,
                after: AccessScope::SHADER_READ,
                queue_transfer: None,
            },
        ]);
        encoder.begin_render_pass(pass);
        for i in 0..DRAWS {
            encoder.insert_marker("draws");
            encoder.set_pipeline(s.draw);
            encoder.set_bind_group(0, s.drawn);
            encoder.push_constants(&(i % 2).to_le_bytes());
            encoder.set_viewport(0.0, 0.0, 8.0, 8.0);
            encoder.set_scissor(0, 0, 8, 8);
            encoder.set_vertex_buffer(0, s.vertices, 0);
            encoder.set_index_buffer(s.indices, 0, IndexFormat::U32);
            encoder.draw(3, 1, 0, 0);
            encoder.draw_indexed(3, 1, 0, 0, 0);
            encoder.draw_indexed_indirect(s.args, 0);
            encoder.draw_indexed_indirect_count(s.args, 0, s.count, 0, 1);
        }
        encoder.end_render_pass();
    }
    encoder.end_marker();
    encoder.resolve_timestamps(s.times, 0, SLOTS);
    let list = encoder.finish();
    let recording = allocations() - start;
    let stats = list.stats();
    assert_eq!(
        (stats.render_passes, stats.draws, stats.skipped),
        (2, DRAWS * 2 * 4, 0),
        "every draw recorded"
    );
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    device.wait_idle().unwrap();
    device.end_frame(0);
    recording
}

const DRAWS: u32 = 64;
/// One outside the passes and two a pass.
const SLOTS: u32 = 7;

fn main() {
    let instance = Instance::new(&InstanceDesc::default()).unwrap();
    let Some(adapter) = instance.best_adapter() else {
        assert!(
            !gpu_required(),
            "{REQUIRE_GPU_VAR}=1 but no Vulkan 1.3 adapter"
        );
        println!("record_alloc: no adapter, skipped");
        return;
    };
    let device = instance
        .create_device(adapter, &DeviceDesc::for_test())
        .unwrap();
    let s = scene(&device);
    // Described once: a pass's list of attachments is the caller's to keep.
    let passes = [(0, 0), (1, 1)].map(|(mip, layer)| {
        let of = |texture| ViewRef::Mip {
            texture,
            mip,
            layer,
        };
        let range = SubresourceRange {
            base_mip: mip,
            mip_count: Some(1),
            base_layer: layer,
            layer_count: Some(1),
        };
        let pass = RenderPassDesc {
            label: "draw".into(),
            color: vec![ColorAttachment::clear(of(s.color), [0.0, 0.0, 0.0, 1.0])],
            depth: Some(DepthAttachment::clear(of(s.depth), 0.0)),
            timestamps: Some(PassTimestamps {
                begin: Some(s.times.at(3 + mip * 2)),
                end: Some(s.times.at(4 + mip * 2)),
            }),
        };
        (range, pass)
    });
    let first = frame(&device, &s, &passes);
    for _ in 0..3 {
        frame(&device, &s, &passes);
    }
    let steady: Vec<u64> = (0..16).map(|_| frame(&device, &s, &passes)).collect();
    println!("record_alloc: {first} allocations recording the first frame, then {steady:?}");
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(
        steady.iter().all(|&n| n == 0),
        "recording a steady frame allocates nothing: {steady:?}"
    );
}
