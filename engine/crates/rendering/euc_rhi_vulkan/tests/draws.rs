//! What drawing on the Vulkan backend promises beyond the shared suite (RHI-12b): passes ordered
//! against dispatches, copies and each other with the layer's synchronisation checks on and no
//! barrier from the caller, and every pass, pipeline and draw the driver must not see refused
//! with a message of the backend's own. On lavapipe here; each test returns early without a Vulkan
//! 1.3 adapter unless `EUC_REQUIRE_GPU=1`.

use euc_rhi::*;
use euc_rhi_vulkan::{CommandEncoder, Device, Instance};

fn device() -> Option<Device> {
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap();
    let Some(best) = instance.best_adapter() else {
        assert!(!gpu_required(), "{REQUIRE_GPU_VAR}=1 without an adapter");
        return None;
    };
    Some(
        instance
            .create_device(best, &DeviceDesc::for_test())
            .unwrap(),
    )
}

fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// The one error logged since the last take: its kind, and its text holds `text`.
#[track_caller]
fn one_error(device: &Device, kind: ValidationKind, text: &str) {
    let errors = device.take_validation_errors();
    assert_eq!(errors.len(), 1, "wanted {text:?}: {errors:?}");
    assert_eq!(errors[0].kind, kind, "{errors:?}");
    assert!(
        errors[0].message.contains(text),
        "wanted {text:?}: {errors:?}"
    );
}

fn buffer(device: &Device, usage: BufferUsage, words: &[u32]) -> Buffer {
    let bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    device
        .create_buffer_init(&BufferDesc::new("words", bytes.len() as u64, usage), &bytes)
        .unwrap()
}

const COLOR: TextureUsage = TextureUsage::COLOR_TARGET
    .union(TextureUsage::SAMPLED)
    .union(TextureUsage::COPY_SRC);

fn texture(device: &Device, size: u32, format: Format, usage: TextureUsage) -> Texture {
    device
        .create_texture(&TextureDesc::d2("target", size, size, format, usage))
        .unwrap()
}

fn layout(device: &Device, stages: ShaderStages, types: &[BindingType]) -> BindGroupLayout {
    let entry = |(i, ty): (usize, &BindingType)| BindGroupLayoutEntry::new(i as u32, stages, *ty);
    let entries = types.iter().enumerate().map(entry).collect();
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("draws", entries))
        .unwrap()
}

/// A pipeline of `source`'s `vs` and `fs` into `Rgba8Unorm`, changed by `edit`.
fn made(
    device: &Device,
    source: &str,
    edit: impl FnOnce(&mut GraphicsPipelineDesc),
) -> Result<PipelineHandle, String> {
    let library = ShaderLibrary::new();
    let mut desc = GraphicsPipelineDesc::new("draws", library.stage(source, "vs"));
    desc.fragment = Some(library.stage(source, "fs"));
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    edit(&mut desc);
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
    match cache.error(handle) {
        None => Ok(handle),
        Some(error) => Err(error),
    }
}

/// A triangle over the whole target at depth 0.5, in `$color`.
macro_rules! full {
    ($color:expr) => {
        concat!(
            "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {\n",
            "    let at = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));\n",
            "    return vec4<f32>(at * 2.0 - 1.0, 0.5, 1.0);\n",
            "}\n",
            "@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {\n",
            "    return ",
            $color,
            ";\n}\n"
        )
    };
}

const WHITE: &str = full!("vec4<f32>(1.0)");

/// Reads a texture at the pixel drawn, from group 0.
const SAMPLE: &str = concat!(
    "@group(0) @binding(0) var image: texture_2d<f32>;\n",
    full!("textureLoad(image, vec2<i32>(at.xy), 0)")
);

/// One vertex attribute at location 0: a position.
fn positions() -> VertexBufferLayout {
    VertexBufferLayout {
        stride: 8,
        step: VertexStepMode::Vertex,
        attributes: vec![VertexAttribute {
            location: 0,
            format: VertexFormat::Float32x2,
            offset: 0,
        }],
    }
}

const PLACED: &str = "\
@vertex fn vs(@location(0) at: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(at, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
";

fn into(target: impl Into<ViewRef>) -> RenderPassDesc<'static> {
    RenderPassDesc {
        label: "draws".into(),
        color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
        ..RenderPassDesc::default()
    }
}

fn pass(
    encoder: &mut CommandEncoder,
    desc: &RenderPassDesc<'_>,
    record: impl FnOnce(&mut CommandEncoder),
) {
    encoder.begin_render_pass(desc);
    record(encoder);
    encoder.end_render_pass();
}

fn submit(device: &Device, record: impl FnOnce(&mut CommandEncoder)) -> EncoderStats {
    let mut encoder = device.encoder(QueueKind::Graphics);
    record(&mut encoder);
    let list = encoder.finish();
    let stats = list.stats();
    let queue = device.queue(QueueKind::Graphics);
    queue.submit(vec![list], &[], &[]).unwrap();
    stats
}

/// Dispatches that write what a pass draws with, passes that write what later passes read, blend
/// over and resolve, and a copy at the end: the caller records no barrier, and the layer sees no
/// hazard between any two.
#[test]
fn passes_wait_for_what_they_read_and_draw_over() {
    let Some(device) = device() else { return };
    let rw = BufferUsage::STORAGE | BufferUsage::COPY_DST;
    // A triangle over the lower left half, its indices, and the arguments that draw it.
    let vertices = buffer(&device, rw | BufferUsage::VERTEX, &[0; 6]);
    let indices = buffer(&device, rw | BufferUsage::INDEX, &[0; 3]);
    let args = buffer(&device, rw | BufferUsage::INDIRECT, &[0; 5]);
    let compute = layout(
        &device,
        ShaderStages::COMPUTE,
        &[BindingType::STORAGE_RW; 3],
    );
    let library = ShaderLibrary::new();
    let source = "\
@group(0) @binding(0) var<storage, read_write> vertices: array<vec2<f32>>;
@group(0) @binding(1) var<storage, read_write> indices: array<u32>;
@group(0) @binding(2) var<storage, read_write> args: array<u32>;
@compute @workgroup_size(1) fn main() {
    vertices[0] = vec2<f32>(-1.0, -1.0);
    vertices[1] = vec2<f32>(1.0, -1.0);
    vertices[2] = vec2<f32>(-1.0, 1.0);
    for (var i = 0u; i < 3u; i++) { indices[i] = i; }
    args[0] = 3u;
    args[1] = 1u;
}";
    let write = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "write".into(),
            shader: library.stage(source, "main"),
            layouts: vec![compute],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let written = device
        .create_bind_group(&BindGroupDesc::sequential(
            "written",
            compute,
            [vertices, indices, args]
                .map(BindingResource::buffer)
                .to_vec(),
        ))
        .unwrap();
    let half = made(&device, PLACED, |desc| {
        desc.vertex_buffers = vec![positions()];
        desc.samples = 4;
    })
    .unwrap();
    let read = layout(&device, ShaderStages::FRAGMENT, &[BindingType::TEXTURE_2D]);
    let copy = made(&device, SAMPLE, |desc| desc.layouts = vec![read]).unwrap();
    let dim = made(&device, full!("vec4<f32>(0.0, 0.0, 0.0, 0.5)"), |desc| {
        desc.color_targets = vec![ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Alpha)];
    })
    .unwrap();
    let many = device
        .create_texture(&TextureDesc {
            samples: 4,
            ..TextureDesc::d2("many", 8, 8, Format::Rgba8Unorm, TextureUsage::COLOR_TARGET)
        })
        .unwrap();
    let [first, second] = [(); 2].map(|()| texture(&device, 8, Format::Rgba8Unorm, COLOR));
    for _ in 0..2 {
        let stats = submit(&device, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("write"));
            encoder.set_pipeline(write);
            encoder.set_bind_group(0, written);
            encoder.dispatch(1, 1, 1);
            encoder.end_compute_pass();
            let mut resolved = into(many);
            resolved.color[0].resolve = Some(first.into());
            resolved.color[0].store = StoreOp::Discard;
            pass(encoder, &resolved, |encoder| {
                encoder.set_pipeline(half);
                encoder.set_vertex_buffer(0, vertices, 0);
                encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                encoder.draw_indexed_indirect(args, 0);
            });
            pass(encoder, &into(second), |encoder| {
                encoder.set_pipeline(copy);
                let of = vec![BindingResource::Texture(first)];
                encoder.bind_transient(0, &BindGroupDesc::sequential("first", read, of));
                encoder.draw(3, 1, 0, 0);
            });
            // Over what the pass before drew: write after write.
            let over = RenderPassDesc {
                color: vec![ColorAttachment::load(second)],
                ..into(second)
            };
            pass(encoder, &over, |encoder| {
                encoder.set_pipeline(dim);
                encoder.draw(3, 1, 0, 0);
            });
        });
        assert_eq!((stats.render_passes, stats.skipped), (3, 0));
        let rgba = device.read_texture_rgba8(second).unwrap();
        let red = |x: usize, y: usize| rgba[(y * 8 + x) * 4];
        assert!(red(0, 7).abs_diff(128) <= 1, "{rgba:?}");
        assert_eq!(red(7, 0), 0, "{rgba:?}");
    }
    no_errors(&device);
}

/// A pass may read the mips it does not draw to, and a depth target it only tests against.
#[test]
fn a_pass_reads_the_parts_it_does_not_write() {
    let Some(device) = device() else { return };
    let chain = device
        .create_texture(&TextureDesc::d2("chain", 8, 8, Format::Rgba8Unorm, COLOR).with_mips(4))
        .unwrap();
    let mip = |mip| ViewRef::Mip {
        texture: chain,
        mip,
        layer: 0,
    };
    let read = layout(&device, ShaderStages::FRAGMENT, &[BindingType::TEXTURE_2D]);
    let down = made(&device, SAMPLE, |desc| desc.layouts = vec![read]).unwrap();
    let white = made(&device, WHITE, |_| {}).unwrap();
    let group = |level: u32| {
        let view = device
            .create_texture_view(
                chain,
                &TextureViewDesc {
                    base_mip: level,
                    mip_count: Some(1),
                    ..TextureViewDesc::default()
                },
            )
            .unwrap();
        BindGroupDesc::sequential("mip", read, vec![BindingResource::View(view)])
    };
    submit(&device, |encoder| {
        pass(encoder, &into(mip(0)), |encoder| {
            encoder.set_pipeline(white);
            encoder.draw(3, 1, 0, 0);
        });
        for level in 1..4 {
            pass(encoder, &into(mip(level)), |encoder| {
                encoder.set_pipeline(down);
                encoder.bind_transient(0, &group(level - 1));
                encoder.draw(3, 1, 0, 0);
            });
        }
    });
    no_errors(&device);
    assert_eq!(device.read_texture(chain, 3, 0).unwrap().bytes, [255; 4]);
    // The mip it draws to is another matter: that draw is left out, and only that one.
    let stats = submit(&device, |encoder| {
        pass(encoder, &into(mip(1)), |encoder| {
            encoder.set_pipeline(down);
            encoder.bind_transient(0, &group(1));
            encoder.draw(3, 1, 0, 0);
            encoder.set_pipeline(white);
            encoder.draw(3, 1, 0, 0);
        });
    });
    assert_eq!((stats.draws, stats.validation_errors), (1, 1));
    one_error(
        &device,
        ValidationKind::EncoderState,
        "is written and used in another way",
    );

    let depth_format = Format::Depth32Float;
    let depth = texture(
        &device,
        8,
        depth_format,
        TextureUsage::DEPTH_STENCIL | TextureUsage::SAMPLED,
    );
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let source = concat!(
        "@group(0) @binding(0) var image: texture_depth_2d;\n",
        full!("vec4<f32>(textureLoad(image, vec2<i32>(at.xy), 0))")
    );
    let read = layout(&device, ShaderStages::FRAGMENT, &[BindingType::DEPTH_2D]);
    let shown = |write| {
        made(&device, source, |desc| {
            desc.layouts = vec![read];
            desc.depth = Some(DepthState::reverse_z(depth_format, write));
        })
        .unwrap()
    };
    let (shows, writes) = (shown(false), shown(true));
    let of = BindGroupDesc::sequential("depth", read, vec![BindingResource::Texture(depth)]);
    let desc = |attachment| RenderPassDesc {
        depth: Some(attachment),
        ..into(color)
    };
    let kept = DepthAttachment {
        read_only: true,
        ..DepthAttachment::load(depth)
    };
    submit(&device, |encoder| {
        pass(encoder, &desc(DepthAttachment::clear(depth, 0.25)), |_| {});
        pass(encoder, &desc(kept), |encoder| {
            encoder.set_pipeline(shows);
            encoder.bind_transient(0, &of);
            encoder.draw(3, 1, 0, 0);
        });
    });
    no_errors(&device);
    assert_eq!(device.read_texture_rgba8(color).unwrap()[0], 64);
    let stats = submit(&device, |encoder| {
        // A pipeline that writes depth has no place in a pass that keeps it.
        pass(encoder, &desc(kept), |encoder| {
            encoder.set_pipeline(writes);
            encoder.draw(3, 1, 0, 0);
        });
    });
    assert_eq!((stats.draws, stats.skipped), (0, 1));
    one_error(&device, ValidationKind::EncoderState, "is read-only");
    submit(&device, |encoder| {
        pass(encoder, &desc(DepthAttachment::load(depth)), |encoder| {
            encoder.set_pipeline(shows);
            encoder.bind_transient(0, &of);
            encoder.draw(3, 1, 0, 0);
        });
    });
    one_error(
        &device,
        ValidationKind::EncoderState,
        "is written and used in another way",
    );
}

/// A depth and stencil target cleared, loaded, discarded and only tested against, with and without
/// a word about its stencil: the layer finds every operation and layout right.
#[test]
fn a_stencil_goes_with_its_depth() {
    let Some(device) = device() else { return };
    let format = Format::Depth24PlusStencil8;
    let depth = texture(&device, 8, format, TextureUsage::DEPTH_STENCIL);
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let draw = |write| {
        made(&device, WHITE, |desc| {
            desc.depth = Some(DepthState::reverse_z(format, write));
        })
        .unwrap()
    };
    let (writes, tests) = (draw(true), draw(false));
    let clear = DepthAttachment::clear(depth, 0.0);
    let load = DepthAttachment::load(depth);
    submit(&device, |encoder| {
        for (attachment, pipeline) in [
            (clear, writes),
            (
                DepthAttachment {
                    stencil: Some((LoadOp::Clear(3), StoreOp::Store)),
                    ..clear
                },
                writes,
            ),
            (
                DepthAttachment {
                    stencil: Some((LoadOp::Load, StoreOp::Discard)),
                    ..load
                },
                tests,
            ),
            (
                DepthAttachment {
                    read_only: true,
                    ..load
                },
                tests,
            ),
            (
                DepthAttachment {
                    load: LoadOp::DontCare,
                    store: StoreOp::Discard,
                    stencil: Some((LoadOp::DontCare, StoreOp::Discard)),
                    ..load
                },
                writes,
            ),
            // No number: cleared to 0, which the driver may be given.
            (DepthAttachment::clear(depth, f32::NAN), writes),
            (DepthAttachment::clear(depth, 7.0), writes),
        ] {
            let desc = RenderPassDesc {
                depth: Some(attachment),
                ..into(color)
            };
            pass(encoder, &desc, |encoder| {
                encoder.set_pipeline(pipeline);
                encoder.draw(3, 1, 0, 0);
            });
        }
    });
    no_errors(&device);
    // Cleared to 1, nothing at 0.5 is nearer.
    assert_eq!(device.read_texture_rgba8(color).unwrap()[0], 0);
}

/// A pass whose attachments cannot be used is reported once; what is recorded in it is skipped,
/// and the list goes on.
#[test]
fn attachments_no_pass_can_have_are_reported() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let small = texture(&device, 4, Format::Rgba8Unorm, COLOR);
    let float = texture(&device, 8, Format::Rgba16Float, COLOR);
    let sampled = texture(&device, 8, Format::Rgba8Unorm, TextureUsage::SAMPLED);
    let gone = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    device.destroy_texture(gone);
    let depth = texture(
        &device,
        8,
        Format::Depth32Float,
        TextureUsage::DEPTH_STENCIL,
    );
    let many = device
        .create_texture(&TextureDesc {
            samples: 4,
            ..TextureDesc::d2("many", 8, 8, Format::Rgba8Unorm, TextureUsage::COLOR_TARGET)
        })
        .unwrap();
    let white = made(&device, WHITE, |_| {}).unwrap();
    let of = |targets: &[Texture]| RenderPassDesc {
        label: "bad".into(),
        color: targets.iter().map(|t| ColorAttachment::load(*t)).collect(),
        ..RenderPassDesc::default()
    };
    let resolving = |from: Texture, to: Texture| {
        let mut desc = of(&[from]);
        desc.color[0].resolve = Some(to.into());
        desc
    };
    let with_depth = |target: Texture| RenderPassDesc {
        depth: Some(DepthAttachment::load(target)),
        ..of(&[color])
    };
    let state = ValidationKind::EncoderState;
    let missing_mip = ViewRef::Mip {
        texture: color,
        mip: 1,
        layer: 0,
    };
    let bad = [
        (of(&[]), state, "has no attachments"),
        (of(&[color; 9]), state, "has 9 colour attachments"),
        (of(&[color, color]), state, "two attachments of one pass"),
        (of(&[color, small]), state, "the pass has [8, 8]"),
        (of(&[color, many]), state, "with 4 samples"),
        (of(&[sampled]), state, "COLOR_TARGET"),
        (of(&[depth]), state, "COLOR_TARGET"),
        (with_depth(small), state, "DEPTH_STENCIL"),
        (of(&[gone]), ValidationKind::InvalidHandle, "destroyed"),
        (resolving(color, small), state, "8"),
        (resolving(float, color), state, "resolves"),
        (resolving(many, float), state, "resolves"),
        (into(missing_mip), state, "mip"),
    ];
    for (desc, kind, text) in &bad {
        let stats = submit(&device, |encoder| {
            pass(encoder, desc, |encoder| {
                encoder.set_pipeline(white);
                encoder.draw(3, 1, 0, 0);
            });
            // The list is as good as before.
            pass(encoder, &into(color), |encoder| {
                encoder.set_pipeline(white);
                encoder.draw(3, 1, 0, 0);
            });
        });
        one_error(&device, *kind, text);
        assert_eq!((stats.draws, stats.skipped), (1, 1), "{text}");
    }
    assert_eq!(device.read_texture_rgba8(color).unwrap()[0], 255);
    no_errors(&device);
}

/// Each draw the driver must not be given is reported, with the backend's own words, and left
/// out; the draws around it stay.
#[test]
fn what_a_draw_lacks_is_reported_and_the_driver_sees_nothing() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let white = made(&device, WHITE, |_| {}).unwrap();
    let placed = made(&device, PLACED, |desc| {
        desc.vertex_buffers = vec![positions()];
    })
    .unwrap();
    let float = made(&device, WHITE, |desc| {
        desc.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
    })
    .unwrap();
    let many = made(&device, WHITE, |desc| desc.samples = 4).unwrap();
    let read = layout(&device, ShaderStages::FRAGMENT, &[BindingType::TEXTURE_2D]);
    let samples = made(&device, SAMPLE, |desc| desc.layouts = vec![read]).unwrap();
    // The triangle over the whole target, and one vertex short of it.
    let corners = [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0].map(f32::to_bits);
    let vertices = buffer(&device, BufferUsage::VERTEX, &corners);
    let short = buffer(&device, BufferUsage::VERTEX, &corners[..5]);
    let indices = buffer(&device, BufferUsage::INDEX, &[0, 1, 2]);
    let args = buffer(&device, BufferUsage::INDIRECT, &[3, 1, 0, 0, 0]);
    let gone = buffer(&device, BufferUsage::VERTEX, &corners);
    device.destroy_buffer(gone);
    type Record<'a> = &'a dyn Fn(&mut CommandEncoder);
    let state = ValidationKind::EncoderState;
    let bad: &[(ValidationKind, &str, Record)] = &[
        (state, "without a pipeline", &|e| e.draw(3, 1, 0, 0)),
        (state, "needs a vertex buffer at 0", &|e| {
            e.set_pipeline(placed);
            e.draw(3, 1, 0, 0);
        }),
        (state, "vertices up to 4; the buffers bound hold 3", &|e| {
            e.set_pipeline(placed);
            e.set_vertex_buffer(0, vertices, 0);
            e.draw(3, 1, 1, 0);
        }),
        (state, "vertices up to 3; the buffers bound hold 2", &|e| {
            e.set_pipeline(placed);
            e.set_vertex_buffer(0, short, 0);
            e.draw(3, 1, 0, 0);
        }),
        (state, "has no bytes", &|e| {
            e.set_pipeline(placed);
            e.set_vertex_buffer(0, vertices, 24);
            e.draw(0, 1, 0, 0);
        }),
        (state, "more than there can be", &|e| {
            e.set_pipeline(white);
            e.draw(2, 1, u32::MAX, 0);
        }),
        (state, "no index buffer is set", &|e| {
            e.set_pipeline(white);
            e.draw_indexed(3, 1, 0, 0, 0);
        }),
        (state, "indices up to 4; the buffer bound holds 3", &|e| {
            e.set_pipeline(white);
            e.set_index_buffer(indices, 0, IndexFormat::U32);
            e.draw_indexed(3, 1, 1, 0, 0);
        }),
        (state, "lacks", &|e| {
            e.set_pipeline(white);
            e.set_index_buffer(vertices, 0, IndexFormat::U32);
            e.draw_indexed(3, 1, 0, 0, 0);
        }),
        (state, "a multiple of 4", &|e| {
            e.set_pipeline(white);
            e.set_index_buffer(indices, 2, IndexFormat::U32);
            e.draw_indexed(1, 1, 0, 0, 0);
        }),
        (ValidationKind::InvalidHandle, "was destroyed", &|e| {
            e.set_pipeline(placed);
            e.set_vertex_buffer(0, gone, 0);
            e.draw(3, 1, 0, 0);
        }),
        (state, "without INDIRECT", &|e| {
            e.set_pipeline(white);
            e.draw_indirect(vertices, 0);
        }),
        (state, "reads 16 bytes at 8", &|e| {
            e.set_pipeline(white);
            e.draw_indirect(args, 8);
        }),
        (state, "reads 40 bytes at 0", &|e| {
            e.set_pipeline(white);
            e.set_index_buffer(indices, 0, IndexFormat::U32);
            e.multi_draw_indexed_indirect(args, 0, 2);
        }),
        (state, "a pipeline for [Rgba16Float]", &|e| {
            e.set_pipeline(float);
            e.draw(3, 1, 0, 0);
        }),
        (state, "with 4 samples", &|e| {
            e.set_pipeline(many);
            e.draw(3, 1, 0, 0);
        }),
        (state, "needs a bind group at 0", &|e| {
            e.set_pipeline(samples);
            e.draw(3, 1, 0, 0);
        }),
        (state, "set_scissor 4 x 8 at 5, 0", &|e| {
            e.set_scissor(5, 0, 4, 8)
        }),
        (state, "set_viewport", &|e| {
            e.set_viewport(0.0, 0.0, f32::NAN, 8.0);
        }),
        (state, "set_viewport", &|e| {
            e.set_viewport(0.0, 0.0, -8.0, 8.0);
        }),
        (state, "outside a compute pass", &|e| e.dispatch(1, 1, 1)),
        (state, "inside a pass", &|e| {
            e.clear_buffer(vertices, 0, None)
        }),
        (state, "end_marker", &|e| e.end_marker()),
    ];
    for (kind, text, record) in bad {
        let stats = submit(&device, |encoder| {
            pass(encoder, &into(color), |encoder| {
                record(encoder);
                encoder.set_pipeline(white);
                encoder.set_viewport(0.0, 0.0, 8.0, 8.0);
                encoder.set_scissor(0, 0, 8, 8);
                encoder.draw(3, 1, 0, 0);
            });
        });
        one_error(&device, *kind, text);
        assert_eq!((stats.draws, stats.indirect_draws), (1, 0), "{text}");
        let rgba = device.read_texture_rgba8(color).unwrap();
        assert_eq!(rgba, [255; 8 * 8 * 4], "{text}");
    }
    // Nothing is wrong with what they were made of.
    submit(&device, |encoder| {
        pass(encoder, &into(color), |encoder| {
            encoder.set_pipeline(placed);
            encoder.set_vertex_buffer(0, vertices, 0);
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            encoder.draw(3, 1, 0, 0);
            encoder.draw_indexed(3, 1, 0, 0, 0);
            encoder.draw_indirect(args, 0);
            encoder.draw_indexed_indirect(args, 0);
        });
    });
    no_errors(&device);
}

/// A draw may not take its vertices, indices or arguments from a buffer its own pass writes: that
/// draw is left out, and one that takes nothing from it stays.
#[test]
fn a_draw_reads_nothing_its_pass_writes() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let usage =
        BufferUsage::STORAGE | BufferUsage::VERTEX | BufferUsage::INDEX | BufferUsage::INDIRECT;
    let corners = [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0].map(f32::to_bits);
    let vertices = buffer(&device, usage, &corners);
    let indices = buffer(&device, usage, &[0, 1, 2]);
    let args = buffer(&device, usage, &[3, 1, 0, 0, 0]);
    let write = layout(&device, ShaderStages::FRAGMENT, &[BindingType::STORAGE_RW]);
    let source = "\
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@vertex fn vs(@location(0) at: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(at, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> {
    data[100] = 1u;
    return vec4<f32>(1.0);
}";
    let writes = made(&device, source, |desc| {
        desc.vertex_buffers = vec![positions()];
        desc.layouts = vec![write];
    })
    .unwrap();
    for written in [vertices, indices, args] {
        let stats = submit(&device, |encoder| {
            pass(encoder, &into(color), |encoder| {
                let of = vec![BindingResource::buffer(written)];
                encoder.set_pipeline(writes);
                encoder.bind_transient(0, &BindGroupDesc::sequential("written", write, of));
                encoder.set_vertex_buffer(0, vertices, 0);
                encoder.set_index_buffer(indices, 0, IndexFormat::U32);
                encoder.draw_indexed_indirect(args, 0);
            });
        });
        assert_eq!(stats.draws, 0);
        one_error(
            &device,
            ValidationKind::EncoderState,
            "is written and used in another way",
        );
    }
}

/// Markers may be left open in a pass, or opened around passes; the driver gets pairs.
#[test]
fn markers_pair_up_inside_and_around_passes() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    submit(&device, |encoder| {
        encoder.begin_marker("frame");
        for _ in 0..2 {
            pass(encoder, &into(color), |encoder| {
                encoder.begin_marker("open");
                encoder.insert_marker("here, with a \0 in it");
                encoder.begin_marker("closed");
                encoder.end_marker();
            });
            encoder.begin_compute_pass(&ComputePassDesc::new("open"));
            encoder.begin_marker("open");
            encoder.end_compute_pass();
        }
        encoder.end_marker();
    });
    // What the driver is given is right whatever is reported of the four left open.
    let errors = device.take_validation_errors();
    assert!(
        errors
            .iter()
            .all(|e| e.kind == ValidationKind::EncoderState),
        "{errors:?}"
    );
}

/// A pipeline that cannot be, or that this adapter cannot have, says why before the driver is
/// asked for it.
#[test]
fn a_pipeline_that_does_not_fit_together_says_why() {
    let Some(device) = device() else { return };
    let attribute = |location, format, offset| VertexAttribute {
        location,
        format,
        offset,
    };
    let with = |attributes: Vec<VertexAttribute>, stride| VertexBufferLayout {
        attributes,
        stride,
        ..positions()
    };
    let two = VertexFormat::Float32x2;
    let refused = |source: &str, edit: &dyn Fn(&mut GraphicsPipelineDesc)| {
        made(&device, source, edit).expect_err("no pipeline")
    };
    let holds = |error: String, text: &str| assert!(error.contains(text), "{error} / {text}");
    holds(
        refused(PLACED, &|_| {}),
        "reads location 0, which no buffer has",
    );
    let format = VertexFormat::Uint32;
    holds(
        refused(PLACED, &|desc| {
            desc.vertex_buffers = vec![with(vec![attribute(0, format, 0)], 8)];
        }),
        "reads location 0 as",
    );
    holds(
        refused(PLACED, &|desc| {
            desc.vertex_buffers = vec![with(vec![attribute(0, two, 4)], 8)];
        }),
        "does not fit a stride of 8",
    );
    holds(
        refused(PLACED, &|desc| {
            let twice = vec![attribute(0, two, 0), attribute(0, two, 8)];
            desc.vertex_buffers = vec![with(twice, 16)];
        }),
        "is given twice",
    );
    holds(
        refused(WHITE, &|desc| {
            desc.color_targets
                .push(ColorTarget::new(Format::Rgba8Unorm));
        }),
        "does not write location 1",
    );
    holds(
        refused(WHITE, &|desc| {
            desc.color_targets = vec![ColorTarget::new(Format::Rgba32Uint)];
        }),
        "to location 0",
    );
    holds(
        refused(WHITE, &|desc| {
            desc.color_targets = vec![ColorTarget::new(Format::Depth32Float)];
        }),
        "is no colour target",
    );
    holds(
        refused(WHITE, &|desc| desc.color_targets.clear()),
        "it has no target",
    );
    holds(
        refused(WHITE, &|desc| desc.samples = 3),
        "3 samples are not supported",
    );
    holds(
        refused(WHITE, &|desc| {
            desc.depth = Some(DepthState::reverse_z(Format::Rgba8Unorm, true));
        }),
        "is no depth target",
    );
    let unwritten = "\
@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
@fragment fn fs(@location(2) at: vec4<f32>) -> @location(0) vec4<f32> { return at; }
";
    holds(
        refused(unwritten, &|_| {}),
        "reads location 2, which the vertex shader does not write",
    );
    let deep = "\
@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
struct Out { @location(0) color: vec4<f32>, @builtin(frag_depth) depth: f32 }
@fragment fn fs() -> Out { return Out(vec4<f32>(1.0), 0.5); }
";
    holds(
        refused(deep, &|_| {}),
        "writes depth, and there is no depth target",
    );
    // The layer was asked about none of them.
    for error in device.take_validation_errors() {
        assert!(!error.message.contains("VUID"), "{error:?}");
    }
}

/// The built-in values a fragment shader takes: `sample_mask`, which naga writes wrongly for Vulkan,
/// is refused, and the others leave one location fewer for its inputs.
#[test]
fn a_fragment_shaders_built_in_values_are_checked() {
    let Some(device) = device() else { return };
    let vertex = "@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n";
    let reads = "@fragment fn fs(@builtin(sample_mask) mask: u32) -> @location(0) vec4<f32> {
    return vec4<f32>(f32(mask));
}";
    let writes = "\
struct Out { @location(0) color: vec4<f32>, @builtin(sample_mask) mask: u32 }
@fragment fn fs() -> Out { return Out(vec4<f32>(1.0), 1u); }";
    let only_ours = |text: &str| {
        let errors = device.take_validation_errors();
        assert!(
            !errors.is_empty()
                && errors
                    .iter()
                    .all(|e| e.message.contains(text) && !e.message.contains("VUID")),
            "wanted {text:?}: {errors:?}"
        );
    };
    for fragment in [reads, writes] {
        let error = made(&device, &format!("{vertex}{fragment}"), |_| {}).unwrap_err();
        assert!(error.contains("sample_mask is not supported"), "{error}");
        only_ours("sample_mask is not supported");
    }

    // One value between the shaders, at `location`; `facing` is the fragment shader's other input.
    let at = |location: u32, facing: bool| {
        let (input, used) = if facing {
            (
                ", @builtin(front_facing) front: bool",
                "select(0.0, 1.0, front)",
            )
        } else {
            ("", "1.0")
        };
        let source = format!(
            "struct Out {{ @builtin(position) at: vec4<f32>, @location({location}) v: vec4<f32> }}
@vertex fn vs() -> Out {{ return Out(vec4<f32>(0.0), vec4<f32>(1.0)); }}
@fragment fn fs(@location({location}) v: vec4<f32>{input}) -> @location(0) vec4<f32> {{
    return v * {used};
}}"
        );
        made(&device, &source, |_| {})
    };
    let last = (15..256)
        .take_while(|location| at(*location, false).is_ok())
        .last();
    let last = last.expect("16 locations between shaders");
    only_ours("between the shaders");
    let error = at(last, true).unwrap_err();
    assert!(error.contains("between the shaders"), "{error}");
    only_ours("between the shaders");
    at(last - 1, true).unwrap();
    no_errors(&device);
}

/// A copy or an in-stream read has no place inside a render pass.
#[test]
fn nothing_is_read_back_inside_a_pass() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let words = buffer(&device, BufferUsage::COPY_SRC, &[4; 16]);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&into(color));
        let read = encoder.read_buffer(words, 0, 4);
        assert!(matches!(read, Err(RhiError::Validation(_))));
        encoder.end_render_pass();
        one_error(&device, ValidationKind::EncoderState, "inside a pass");
        drop(encoder.read_buffer(words, 0, 4).unwrap());
    });
    no_errors(&device);
}

/// Recording a pass on a lost device, or on a queue with no graphics, fails without a panic.
#[test]
fn passes_with_nowhere_to_go_are_harmless() {
    let Some(device) = device() else { return };
    let color = texture(&device, 8, Format::Rgba8Unorm, COLOR);
    let white = made(&device, WHITE, |_| {}).unwrap();
    let draw = |encoder: &mut CommandEncoder| {
        pass(encoder, &into(color), |encoder| {
            encoder.set_pipeline(white);
            encoder.draw(3, 1, 0, 0);
        });
    };
    let mut open = device.encoder(QueueKind::Graphics);
    open.begin_render_pass(&into(color));
    open.set_pipeline(white);
    open.draw(3, 1, 0, 0);
    device.simulate_loss("test");
    open.draw(3, 1, 0, 0);
    drop(open.finish());
    let mut encoder = device.encoder(QueueKind::Graphics);
    draw(&mut encoder);
    drop(encoder.finish());
}
