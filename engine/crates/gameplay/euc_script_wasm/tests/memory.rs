//! What a module compiled to is freed with it: `wasmi` keeps compiled code until its engine
//! drops, so a host that shared one engine would grow with every module it refused, replaced or
//! unloaded. Its own binary, one test at a time, so the counting allocator sees nothing else.

mod common;

use std::sync::{Mutex, PoisonError};

use common::*;
use euc_memory::CountingAllocator;
use euc_script_wasm::WasmError;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

static ALONE: Mutex<()> = Mutex::new(());

/// What the test harness's own threads may keep meanwhile. One kept module is far more.
const NOISE: u64 = 16 << 10;

/// A module of 200 functions, with `import` as its first field.
fn big(import: &str) -> Vec<u8> {
    let step = "(local.set 0 (i32.add (i32.mul (local.get 0) (i32.const 3)) (i32.const 7)))";
    let body = format!(
        "(func (param i32) (result i32) {} (local.get 0))",
        step.repeat(20)
    );
    assemble(&format!(
        "(module {import} (memory (export \"memory\") 1) \
         (func (export \"run-system\") (param i32 i64 f64)) {})",
        body.repeat(200)
    ))
}

/// Runs `round` until its caches are warm, then 20 times more, and checks that nothing stays.
fn keeps_nothing(mut round: impl FnMut()) {
    for _ in 0..5 {
        round();
    }
    let before = GLOBAL.report().live_bytes;
    for _ in 0..20 {
        round();
    }
    let kept = GLOBAL.report().live_bytes.saturating_sub(before);
    assert!(kept < NOISE, "20 rounds kept {kept} bytes");
}

#[test]
fn refused_loads_keep_no_memory() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rig = Rig::new(settings());
    // Refused at linking, after it was compiled.
    let bytes = big("(import \"env\" \"nothing\" (func))");
    keeps_nothing(|| {
        let refused = rig.load(&bytes, &manifest("big"), &everything());
        assert!(
            matches!(refused, Err(WasmError::UnknownImport { .. })),
            "{refused:?}"
        );
    });
}

#[test]
fn reloads_and_unloads_keep_no_memory() {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut rig = Rig::new(settings());
    let bytes = big("");
    let tick = |rig: &mut Rig| {
        let env = euc_script::TickEnv::fixed(rig.tick, DT);
        rig.tick += 1;
        assert_eq!(rig.host.tick(&mut rig.world, &env).faults, []);
    };
    let id = rig
        .load(&bytes, &manifest("big"), &everything())
        .unwrap_or_else(|err| panic!("{err}"));
    keeps_nothing(|| {
        rig.host
            .reload(id, &bytes, &manifest("big"), &everything(), &rig.bindings)
            .unwrap();
        tick(&mut rig);
    });
    rig.host.unload(id).unwrap();
    keeps_nothing(|| {
        let id = rig
            .load(&bytes, &manifest("big"), &everything())
            .unwrap_or_else(|err| panic!("{err}"));
        tick(&mut rig);
        rig.host.unload(id).unwrap();
    });
}
