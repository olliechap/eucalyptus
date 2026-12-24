//! VER-07: fuzz targets for what the sandbox reads (`euc_verify_harness::fuzz`): a manifest, a
//! module's bytes, and a module that loads and runs. One test, so the counting allocator
//! measures one input at a time. `cargo test` runs a short smoke; the nightly `xtask fuzz` runs
//! each target for longer with a new seed.

mod common;

use common::*;
use euc_memory::CountingAllocator;
use euc_script::TickEnv;
use euc_script_wasm::{CapabilityGroup, ModManifest, WasmError, WasmFault, WasmHost, WasmSettings};
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// 1 MiB is the least a manifest can ask for, and what the guests here start with fits it.
const MEMORY_MB: u32 = 1;

/// The guest's memory cap plus the interpreter's own 1 MiB value stack; a large module may ask for
/// more, in proportion to its size.
const BOUND: AllocBound = AllocBound {
    floor: 4 << 20,
    per_byte: 256,
};

fn manifests() -> Vec<Vec<u8>> {
    [
        r#"(id: "a", name: "A", version: "1", api: "euc:game@0.1", systems: ["go"])"#,
        r#"(id: "chimes", name: "Wind chimes", version: "1.0.0", api: "euc:game@0.1",
            capabilities: ["ecs-read", "log"], systems: ["chime", "rest"],
            memory_mb: Some(16), deterministic: true)"#,
    ]
    .into_iter()
    .map(|text| text.as_bytes().to_vec())
    .collect()
}

fn modules() -> Vec<Vec<u8>> {
    [
        "good",
        "idle",
        "mixer",
        "nans",
        "realloc_grows",
        "recursion",
        "memory_bomb",
        "bulk_fill",
        "long_error",
        "endless_host_calls",
    ]
    .into_iter()
    .map(guest)
    .collect()
}

fn limits() -> WasmSettings {
    WasmSettings {
        max_memory_mb: MEMORY_MB,
        fuel_per_call: 20_000,
        ..WasmSettings::default()
    }
}

/// Every group but `events`, whose one function panics on purpose.
fn asks() -> ModManifest {
    let mut manifest = manifest("fuzz");
    manifest.capabilities.remove(&CapabilityGroup::Events);
    manifest.systems = vec!["first".into(), "second".into()];
    manifest
}

#[test]
fn fuzz_decoders() {
    for seed in manifests() {
        ModManifest::from_ron(std::str::from_utf8(&seed).unwrap()).unwrap();
    }
    let bound = bindings();
    let mut host = WasmHost::new(limits(), new_world());
    for seed in modules() {
        host.load(&seed, &asks(), &everything(), &bound).unwrap();
    }
    let runs = bindings();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("manifest", manifests(), |bytes| {
            round_trip(
                bytes,
                |bytes| ModManifest::from_ron(&String::from_utf8_lossy(bytes)),
                |manifest| ron::to_string(manifest).unwrap().into_bytes(),
            );
        }))
        .target(
            Target::new("module_bytes", modules(), move |bytes| {
                let mut host = WasmHost::new(limits(), new_world());
                // A caught panic is a bug to find, not an answer.
                if let Err(err) = host.load(bytes, &asks(), &everything(), &bound) {
                    assert!(!matches!(err, WasmError::Panicked(_)), "{err}");
                }
            })
            .alloc_bound(BOUND),
        )
        .target(
            Target::new("module_run", modules(), move |bytes| {
                let mut host = WasmHost::new(limits(), new_world());
                let Ok(id) = host.load(bytes, &asks(), &everything(), &runs) else {
                    return;
                };
                let mut world = room();
                for tick in 0..3 {
                    for (_, fault) in host.tick(&mut world, &TickEnv::fixed(tick, DT)).faults {
                        assert!(!matches!(fault, WasmFault::Panic(_)), "{fault}");
                    }
                    // Two systems and an `_initialize` at most.
                    assert!(host.stats(id).unwrap().fuel_last_tick <= 3 * 20_000);
                    assert!(host.stats(id).unwrap().memory_bytes <= 1 << 20);
                }
                // The caller has its own world back, with nothing spawned or removed.
                assert_eq!(world.entities().count(), 3);
            })
            .alloc_bound(BOUND),
        )
        .run_or_panic();
}
