//! `bench_graph_compile_cached` and `bench_graph_compile_cold` (REND-11): the time of
//! `RenderGraph::compile` alone for a 300-pass graph, with the topology cache holding its shape
//! and with none. Each sample builds the graph untimed, then times its compile. Run them by
//! hand optimised:
//! `cargo test --release -p euc_renderer --test bench_graph_compile -- --ignored --nocapture`.

use std::time::Instant;

use euc_renderer::{
    BufferRead, CompileOptions, GraphCache, GraphTextureDesc, InsertionPoint, PassKind,
    RenderGraph, TextureRead, ViewId,
};
use euc_rhi::TextureState;
use euc_rhi::{AccessScope, Buffer, BufferDesc, BufferUsage, Device, Format, LoadOp, StoreOp};

const VIEWS: u32 = 4;
/// Passes a view: a chain of full-screen passes, a history pass and the output.
const CHAIN: usize = 73;
const PASSES: usize = VIEWS as usize * (CHAIN + 2);

/// Four views of 75 passes: each chain pass samples the last two textures and an imported
/// buffer and writes the next (sizes alternate, so transients alias), then a history pass and
/// a pass into the exported output.
fn graph(buffer: Buffer) -> RenderGraph {
    let mut g = RenderGraph::new();
    let names: Vec<String> = (0..=CHAIN).map(|i| format!("t{i}")).collect();
    for v in 0..VIEWS {
        let view = ViewId(v);
        g.begin_view(view);
        for (i, name) in names.iter().enumerate() {
            let side = if i % 2 == 0 { 256 } else { 128 };
            g.create_texture(name, GraphTextureDesc::new(side, side, Format::Rgba16Float));
        }
        let out = g.create_texture(
            "output",
            GraphTextureDesc::new(256, 256, Format::Rgba8Unorm),
        );
        g.export_texture(out, TextureState::CopySrc);
        g.import_buffer("params", buffer, AccessScope::COPY_DST);
        g.history_texture(
            view,
            "history",
            GraphTextureDesc::new(256, 256, Format::Rgba16Float),
        );
        for i in 1..=CHAIN {
            let (a, b, target) = (
                names[i - 1].clone(),
                names[i.saturating_sub(2)].clone(),
                names[i].clone(),
            );
            g.add_pass(
                &format!("chain{i}"),
                InsertionPoint::Post,
                PassKind::Raster,
                move |p| {
                    for name in [&a, &b] {
                        let t = p.texture(name).unwrap();
                        p.read_texture(t, TextureRead::Sampled);
                    }
                    let params = p.buffer("params").unwrap();
                    p.read_buffer(params, BufferRead::Uniform);
                    let t = p.texture(&target).unwrap();
                    p.color_target(0, t, LoadOp::Clear([0.0; 4]), StoreOp::Store);
                    Box::new(|_| {})
                },
            );
        }
        let last = names[CHAIN].clone();
        g.add_pass(
            "history",
            InsertionPoint::Post,
            PassKind::Raster,
            move |p| {
                let t = p.texture(&last).unwrap();
                p.read_texture(t, TextureRead::Sampled);
                let previous = p.texture("history.previous").unwrap();
                p.read_texture(previous, TextureRead::Sampled);
                let current = p.texture("history.current").unwrap();
                p.color_target(0, current, LoadOp::Load, StoreOp::Store);
                p.side_effect();
                Box::new(|_| {})
            },
        );
        let last = names[CHAIN].clone();
        g.add_pass(
            "output",
            InsertionPoint::Present,
            PassKind::Raster,
            move |p| {
                let t = p.texture(&last).unwrap();
                p.read_texture(t, TextureRead::Sampled);
                let out = p.texture("output").unwrap();
                p.color_target(0, out, LoadOp::Load, StoreOp::Store);
                Box::new(|_| {})
            },
        );
        g.end_view();
    }
    assert_eq!(g.pass_count(), PASSES);
    g
}

/// Times `samples` compiles, each of a freshly built graph, through `cache` when given.
fn compile_times(buffer: Buffer, mut cache: Option<&mut GraphCache>) -> Vec<f64> {
    let options = CompileOptions::default();
    let samples = euc_verify_harness::bench::sample_count();
    (0..=samples)
        .map(|_| {
            let g = graph(buffer);
            let started = Instant::now();
            let compiled = match cache.as_deref_mut() {
                Some(cache) => g.compile_cached(&options, cache),
                None => g.compile(&options),
            }
            .expect("compile");
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(compiled.execution_order().len(), PASSES);
            std::hint::black_box(compiled);
            ms
        })
        // The first compile fills the cache and warms up.
        .skip(1)
        .collect()
}

fn buffer() -> Option<Buffer> {
    let device = Device::headless_for_test()?;
    device
        .create_buffer(&BufferDesc::new("bench.params", 256, BufferUsage::UNIFORM))
        .ok()
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_graph_compile_cached() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(buffer) = buffer() else { return };
    let mut cache = GraphCache::new();
    let samples = compile_times(buffer, Some(&mut cache));
    assert_eq!(cache.stats().misses, 1, "one shape, compiled cold once");
    euc_verify_harness::bench::record("euc_renderer::bench_graph_compile_cached", "ms", &samples);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_graph_compile_cold() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(buffer) = buffer() else { return };
    let samples = compile_times(buffer, None);
    euc_verify_harness::bench::record("euc_renderer::bench_graph_compile_cold", "ms", &samples);
}
