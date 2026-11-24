//! The render graph's topology cache (REND-11): a graph with the last compile's shape reuses
//! its schedule, which agrees with a cold compile in everything a reader sees, while executors
//! and imported handles stay each frame's own; any change of shape compiles cold. The tests
//! that make handles return early without an adapter.

use std::sync::{Arc, Mutex};

use euc_renderer::{
    BufferRead, CompileOptions, CompiledGraph, FrameContext, GraphCache, GraphTextureDesc,
    InsertionPoint, PassKind, RenderGraph, ResourcePool, TextureRead, TextureWrite, ViewId,
};
use euc_rhi::{
    AccessScope, Buffer, BufferDesc, BufferUsage, Device, Format, LoadOp, QueueKind, StoreOp,
    Texture, TextureDesc, TextureState, TextureUsage,
};

/// What a frame's executors saw: the frame's tag and the imported texture they resolved.
type Marks = Arc<Mutex<Vec<(u32, Option<Texture>)>>>;

/// One frame's graph inputs; a change in any field but `tag` and the handles is a new topology.
#[derive(Clone)]
struct Shape {
    views: u32,
    size: u32,
    /// Adds a pass that writes a texture nothing reads (culled).
    extra: bool,
    /// The lighting pass reads the G-buffer's depth as well.
    reads_depth: bool,
    sky_state: TextureState,
    tag: u32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            views: 2,
            size: 16,
            extra: false,
            reads_depth: false,
            sky_state: TextureState::ShaderRead,
            tag: 0,
        }
    }
}

struct Inputs {
    sky: Texture,
    lights: Buffer,
}

fn inputs(device: &Device) -> Inputs {
    let sky = device
        .create_texture(&TextureDesc::d2(
            "test.sky",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    let lights = device
        .create_buffer(&BufferDesc::new("test.lights", 64, BufferUsage::STORAGE))
        .unwrap();
    Inputs { sky, lights }
}

fn colour(size: u32) -> GraphTextureDesc {
    GraphTextureDesc::new(size, size, Format::Rgba16Float)
}

/// A deferred-like frame per view: G-buffer, lighting (reading an imported sky and light
/// buffer), a history pass, tonemap into an exported output, and a pass that is culled.
fn graph(shape: &Shape, inputs: &Inputs, marks: &Marks) -> RenderGraph {
    let mut g = RenderGraph::new();
    for v in 0..shape.views {
        let view = ViewId(v);
        g.begin_view(view);
        let size = shape.size;
        g.create_texture("albedo", colour(size));
        g.create_texture(
            "depth",
            GraphTextureDesc::new(size, size, Format::Depth32Float),
        );
        g.create_texture("hdr", colour(size));
        g.create_texture("unused", colour(size));
        let out = g.create_texture(
            "output",
            GraphTextureDesc::new(size, size, Format::Rgba8Unorm),
        );
        g.export_texture(out, TextureState::CopySrc);
        g.import_texture("sky", inputs.sky, shape.sky_state);
        g.import_buffer("lights", inputs.lights, AccessScope::COPY_DST);
        g.history_texture(view, "taa", colour(size));
        let tag = shape.tag;
        let mark = move |marks: &Marks, seen: Option<Texture>| {
            marks.lock().unwrap().push((tag, seen));
        };
        let m = Arc::clone(marks);
        g.add_pass(
            "gbuffer",
            InsertionPoint::MaterialResolve,
            PassKind::Raster,
            move |p| {
                let albedo = p.texture("albedo").unwrap();
                let depth = p.texture("depth").unwrap();
                p.color_target(0, albedo, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                p.depth_target(depth, LoadOp::Clear(0.0), StoreOp::Store);
                Box::new(move |_| mark(&m, None))
            },
        );
        let (m, reads_depth) = (Arc::clone(marks), shape.reads_depth);
        g.add_pass(
            "lighting",
            InsertionPoint::Lighting,
            PassKind::Raster,
            move |p| {
                let albedo = p.texture("albedo").unwrap();
                p.read_texture(albedo, TextureRead::Sampled);
                if reads_depth {
                    let depth = p.texture("depth").unwrap();
                    p.read_texture(depth, TextureRead::Sampled);
                }
                let sky = p.texture("sky").unwrap();
                let sky = p.read_texture(sky, TextureRead::Sampled);
                let lights = p.buffer("lights").unwrap();
                p.read_buffer(lights, BufferRead::Storage);
                let hdr = p.texture("hdr").unwrap();
                p.color_target(0, hdr, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                Box::new(move |ctx| mark(&m, ctx.texture(sky)))
            },
        );
        let m = Arc::clone(marks);
        g.add_pass(
            "taa",
            InsertionPoint::Post,
            PassKind::Compute { async_ok: false },
            move |p| {
                let hdr = p.texture("hdr").unwrap();
                p.read_texture(hdr, TextureRead::Sampled);
                let previous = p.texture("taa.previous").unwrap();
                p.read_texture(previous, TextureRead::Sampled);
                let current = p.texture("taa.current").unwrap();
                p.write_texture(current, TextureWrite::Storage);
                p.side_effect();
                Box::new(move |_| mark(&m, None))
            },
        );
        let m = Arc::clone(marks);
        g.add_pass(
            "tonemap",
            InsertionPoint::Post,
            PassKind::Raster,
            move |p| {
                let hdr = p.texture("hdr").unwrap();
                p.read_texture(hdr, TextureRead::Sampled);
                let out = p.texture("output").unwrap();
                p.color_target(0, out, LoadOp::Clear([0.0, 0.0, 0.0, 1.0]), StoreOp::Store);
                Box::new(move |_| mark(&m, None))
            },
        );
        if shape.extra {
            g.add_pass("extra", InsertionPoint::Post, PassKind::Raster, move |p| {
                let t = p.texture("unused").unwrap();
                p.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                Box::new(|_| {})
            });
        }
        g.end_view();
    }
    g
}

/// Every field of a compiled graph a reader sees, with the dump's frame fixed.
fn summary(c: &CompiledGraph) -> String {
    let barriers: Vec<String> = (0..c.execution_order().len())
        .map(|p| format!("{:?}", c.barriers(p)))
        .collect();
    format!(
        "order {:?}\nculled {:?}\nedges {:?}\nbarriers {barriers:?}\nfinal {:?}\nslots {:?}\n\
         alias {:?}\nresources {:?}\npasses {:?}\ncount {}\n{}",
        c.execution_order(),
        c.culled(),
        c.edges(),
        c.final_barriers(),
        c.physical_slots(),
        c.alias_report(),
        c.resources()
            .iter()
            .map(|r| (&r.name, r.lifetime, r.slot, r.texture_usage, r.buffer_usage))
            .collect::<Vec<_>>(),
        c.passes(),
        c.barrier_count(),
        c.to_json(7),
    )
}

fn marks() -> Marks {
    Arc::default()
}

fn run(device: &Device, compiled: CompiledGraph) {
    let mut pool = ResourcePool::new();
    let frame = FrameContext::new(Vec::new(), 0, Vec::new());
    let mut encoder = device.encoder(QueueKind::Graphics);
    compiled
        .execute(device, &mut encoder, &mut pool, &frame, None)
        .unwrap();
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    device.wait_idle().unwrap();
}

#[test]
fn a_hit_agrees_with_a_cold_compile() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let inputs = inputs(&device);
    let options = CompileOptions::default();
    let shape = Shape::default();
    let cold = graph(&shape, &inputs, &marks()).compile(&options).unwrap();
    assert!(!cold.cache_hit());
    let mut cache = GraphCache::new();
    let first = graph(&shape, &inputs, &marks())
        .compile_cached(&options, &mut cache)
        .unwrap();
    assert!(!first.cache_hit(), "an empty cache misses");
    let hit = graph(&shape, &inputs, &marks())
        .compile_cached(&options, &mut cache)
        .unwrap();
    assert!(hit.cache_hit(), "the same shape hits");
    assert_eq!(cache.stats().hits, 1);
    assert_eq!(cache.stats().misses, 1);
    assert_eq!(summary(&hit), summary(&cold));
    assert_eq!(summary(&first), summary(&cold));
    assert_eq!(
        cold.culled().len(),
        0,
        "the side-effect history pass is kept"
    );
    assert!(hit.to_json(3).starts_with("{\"frame\":3,\"passes\":["));
    assert_ne!(hit.to_json(3), hit.to_json(4), "the dump carries its frame");
}

#[test]
fn a_hit_runs_this_frames_executors_with_this_frames_handles() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let options = CompileOptions::default();
    let mut cache = GraphCache::new();
    let first_inputs = inputs(&device);
    let first = marks();
    let shape = Shape {
        tag: 1,
        ..Shape::default()
    };
    let compiled = graph(&shape, &first_inputs, &first)
        .compile_cached(&options, &mut cache)
        .unwrap();
    run(&device, compiled);
    // The same shape with another sky and light buffer of the same descriptions.
    let second_inputs = inputs(&device);
    assert_ne!(second_inputs.sky, first_inputs.sky);
    let second = marks();
    let shape = Shape { tag: 2, ..shape };
    let compiled = graph(&shape, &second_inputs, &second)
        .compile_cached(&options, &mut cache)
        .unwrap();
    assert!(compiled.cache_hit());
    run(&device, compiled);
    let second = second.lock().unwrap();
    assert_eq!(second.len(), 8, "four passes in each of two views ran");
    assert!(
        second.iter().all(|(tag, _)| *tag == 2),
        "this frame's executors"
    );
    let skies: Vec<Texture> = second.iter().filter_map(|(_, sky)| *sky).collect();
    assert_eq!(skies, [second_inputs.sky; 2], "this frame's imported sky");
    assert_eq!(first.lock().unwrap().len(), 8, "the first frame's ran once");
}

#[test]
fn a_change_of_shape_compiles_cold() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let inputs = inputs(&device);
    let options = CompileOptions::default();
    let base = Shape::default();
    let changes: Vec<(&str, Shape, CompileOptions)> = vec![
        (
            "a resized texture",
            Shape {
                size: 32,
                ..base.clone()
            },
            options,
        ),
        (
            "an added pass",
            Shape {
                extra: true,
                ..base.clone()
            },
            options,
        ),
        (
            "a changed access",
            Shape {
                reads_depth: true,
                ..base.clone()
            },
            options,
        ),
        (
            "an imported texture's state",
            Shape {
                sky_state: TextureState::CopySrc,
                ..base.clone()
            },
            options,
        ),
        (
            "another view",
            Shape {
                views: 3,
                ..base.clone()
            },
            options,
        ),
        (
            "other options",
            base.clone(),
            CompileOptions {
                alias_transients: false,
                ..options
            },
        ),
    ];
    for (what, shape, changed) in changes {
        let mut cache = GraphCache::new();
        graph(&base, &inputs, &marks())
            .compile_cached(&options, &mut cache)
            .unwrap();
        let compiled = graph(&shape, &inputs, &marks())
            .compile_cached(&changed, &mut cache)
            .unwrap();
        assert!(!compiled.cache_hit(), "{what} misses");
        let cold = graph(&shape, &inputs, &marks()).compile(&changed).unwrap();
        assert_eq!(summary(&compiled), summary(&cold), "{what}");
        // And the new shape is the one kept.
        let again = graph(&shape, &inputs, &marks())
            .compile_cached(&changed, &mut cache)
            .unwrap();
        assert!(again.cache_hit(), "{what}: kept");
    }
}

#[test]
fn invalid_graphs_are_not_cached_and_hazards_still_fail() {
    let options = CompileOptions::default();
    let mut cache = GraphCache::new();
    // A pass that samples and writes one texture: a hazard, found on every compile.
    let hazard = || {
        let mut g = RenderGraph::new();
        let t = g.create_texture("t", colour(8));
        g.export_texture(t, TextureState::CopySrc);
        g.add_pass("loop", InsertionPoint::Post, PassKind::Raster, |p| {
            let t = p.texture("t").unwrap();
            p.read_texture(t, TextureRead::Sampled);
            p.color_target(0, t, LoadOp::Load, StoreOp::Store);
            Box::new(|_| {})
        });
        g
    };
    for _ in 0..2 {
        assert!(hazard().compile_cached(&options, &mut cache).is_err());
    }
    // A handle from another graph names no resource here: a declaration error, so the graph
    // is never cached and never hits.
    let unknown = || {
        let mut other = RenderGraph::new();
        other.create_texture("a", colour(8));
        let stranger = other.create_texture("b", colour(8));
        let mut g = RenderGraph::new();
        let t = g.create_texture("t", colour(8));
        g.export_texture(t, TextureState::CopySrc);
        g.add_pass("p", InsertionPoint::Post, PassKind::Raster, move |p| {
            let t = p.texture("t").unwrap();
            p.color_target(0, t, LoadOp::Load, StoreOp::Store);
            p.read_texture(stranger, TextureRead::Sampled);
            Box::new(|_| {})
        });
        g
    };
    let lenient = CompileOptions {
        validate: false,
        ..options
    };
    for _ in 0..2 {
        let compiled = unknown().compile_cached(&lenient, &mut cache).unwrap();
        assert!(!compiled.cache_hit());
    }
    assert_eq!(cache.stats().hits, 0);
}
