//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): the impact table
//! (RON) and an effect's `.mvfx` loaded into the CPU world, as a game or a mod ships them. One
//! test, so the counting allocator measures one input at a time. `cargo test` runs a short smoke;
//! the nightly `xtask fuzz` runs each target for longer with a new seed.

use euc_memory::CountingAllocator;
use euc_physics::SurfaceType;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};
use euc_vfx::{
    system_from_mvfx, ImpactKind, ImpactTable, ImpactTableSource, VfxSettings, VfxWorld,
    EXAMPLE_IMPACT_EFFECT, EXAMPLE_IMPACT_TABLE, EXAMPLE_RAIN_EFFECT,
};
use euc_vfx_graph::{load_mvfx, ModuleRegistry, EXAMPLE_EFFECT};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// The smallest table: one kind on one surface.
const ONE: &str = r#"(
    version: 1,
    name: "one",
    surfaces: { "default": 0 },
    kinds: ["hit"],
    entries: [(kind: "hit", surface: "default", cue: (sound: Some("s")))],
)"#;

fn text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes).ok()
}

fn read_table(bytes: &[u8]) -> Result<ImpactTableSource, String> {
    ImpactTableSource::from_ron(text(bytes).ok_or("not text")?).map_err(|e| e.to_string())
}

#[test]
fn fuzz_decoders() {
    let tables: Vec<Vec<u8>> = [EXAMPLE_IMPACT_TABLE, ONE]
        .iter()
        .map(|t| t.as_bytes().to_vec())
        .collect();
    for t in &tables {
        ImpactTable::from_ron(text(t).unwrap(), &[], &[]).unwrap();
    }
    let effects: Vec<Vec<u8>> = [EXAMPLE_EFFECT, EXAMPLE_IMPACT_EFFECT, EXAMPLE_RAIN_EFFECT]
        .iter()
        .map(|t| t.as_bytes().to_vec())
        .collect();
    for e in &effects {
        system_from_mvfx(text(e).unwrap()).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new("vfx_impact_table", tables, |bytes| {
            round_trip(bytes, read_table, |s| {
                euc_reflect::to_ron(s)
                    .expect("a read table writes")
                    .into_bytes()
            });
            let Some(text) = text(bytes) else { return };
            if let Ok(table) = ImpactTable::from_ron(text, &[SurfaceType(0)], &[]) {
                // What a hit does next: look its cue up.
                for (kind, _) in table.kinds() {
                    for (surface, _) in table.surfaces() {
                        let _ = table.lookup(kind, surface, 150.0);
                    }
                }
                let _ = table.lookup(ImpactKind::from_name("missing"), SurfaceType(9), 0.0);
            }
        }))
        .target(Target::new("vfx_effect_load", effects, |bytes| {
            let Some(text) = text(bytes) else { return };
            // The graph's own round trip is `euc_vfx_graph`'s target; this one loads what it
            // reads into the CPU world, as a game does.
            let registry = ModuleRegistry::builtin();
            if let Ok(graph) = load_mvfx(text, &registry) {
                let mut world = VfxWorld::new(VfxSettings::default());
                let _ = world.load_graph(&graph);
                if let Ok(system) = graph.lower(&registry) {
                    let _ = world.load(&system);
                }
            }
        }))
        .run_or_panic();
}
