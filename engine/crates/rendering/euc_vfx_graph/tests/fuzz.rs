//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): an effect's
//! `.mvfx` text, of either version, which a game or a mod ships. One test, so the counting
//! allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_vfx_graph::{load_mvfx, ModuleRegistry, VfxGraph, VfxSystem, EXAMPLE_EFFECT};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// A version 2 graph: a puff whose spawn count and colour are user parameters.
const PUFF: &str = r#"(
    version: 2,
    name: "example_puff",
    category: Ambient,
    bounds_m: 2.0,
    user_params: [
        (name: "count", default: Int(32)),
        (name: "tint", default: ColorCurve([(0.0, (0.6, 0.7, 1.0, 1.0)), (1.0, (0.6, 0.7, 1.0, 0.0))])),
    ],
    emitters: [
        (
            name: "puff",
            max_particles: 256,
            nodes: [
                (module: "SpawnBurst", stage: Spawn, inputs: {"count": User("count")}),
                (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(0.5)), "max_s": Value(Float(0.9))}),
                (module: "VelocityRadial", stage: Init, inputs: {"min_mps": Value(Float(0.5)), "max_mps": Value(Float(1.0))}),
                (module: "Drag", stage: Update, inputs: {"per_second": Value(Float(2.0))}),
                (module: "ColorOverLife", stage: Update, inputs: {"keys": User("tint")}),
                (module: "Sprite", stage: Render, inputs: {"blend": Value(Choice("Additive"))}),
            ],
        ),
    ],
)"#;

/// The smallest version 1 effect: one emitter that spawns once and draws.
const BURST: &str = r#"(
    version: 1,
    name: "burst",
    category: Ambient,
    determinism: Cosmetic,
    bounds_m: 1.0,
    emitters: [
        (
            name: "b",
            max_particles: 8,
            modules: [SpawnBurst(at_s: 0.0, count: 4), Lifetime(min_s: 0.5, max_s: 0.5), Sprite(blend: Alpha, soft_m: 0.0)],
        ),
    ],
)"#;

#[test]
fn fuzz_decoders() {
    let registry = ModuleRegistry::builtin();
    let converted = VfxGraph::from_v1(&VfxSystem::example().unwrap())
        .to_ron()
        .unwrap();
    let effects: Vec<Vec<u8>> = [EXAMPLE_EFFECT, PUFF, BURST, &converted]
        .iter()
        .map(|t| t.as_bytes().to_vec())
        .collect();
    for e in &effects {
        load_mvfx(std::str::from_utf8(e).unwrap(), &registry).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new("vfx_mvfx", effects, move |bytes| {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return;
            };
            let load = |b: &[u8]| load_mvfx(std::str::from_utf8(b).expect("text"), &registry);
            round_trip(text.as_bytes(), load, |g| {
                g.to_ron().expect("a loaded graph writes").into_bytes()
            });
            if let Ok(graph) = load_mvfx(text, &registry) {
                // The runtime's loading path: lower the graph and compile its kernels.
                if let Ok(system) = graph.lower(&registry) {
                    let _ = system.compile();
                }
                let _ = graph.compile(&registry);
            }
        }))
        .run_or_panic();
}
