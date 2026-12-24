//! The same module gives the same world and the same fuel on every run (module spec, invariant
//! 3). CI runs this suite in debug and in release against one golden.

mod common;

use std::time::Duration;

use common::*;
use euc_ecs::World;
use euc_script::{ScriptModuleId, TickEnv};
use euc_script_wasm::{ModManifest, WasmBindings, WasmHost};

/// The `mixer` guest's world hash and total fuel after 2,000 ticks. A change here is a change
/// to what every mod computes: a bump of the interpreter, or of a cost, that a person reviews.
const GOLDEN: (u64, u64) = (0x1053_2065_1b6d_99f8, 6_324_148);

fn mixer() -> ModManifest {
    let mut manifest = manifest("mixer");
    manifest.systems = vec!["walk".into(), "fold".into()];
    manifest
}

struct Run {
    host: WasmHost<World>,
    world: World,
    bindings: WasmBindings<World>,
    id: ScriptModuleId,
    tick: u64,
}

impl Run {
    fn new() -> Self {
        let mut host = WasmHost::new(settings(), new_world());
        let bindings = bindings();
        let id = host
            .load(&guest("mixer"), &mixer(), &everything(), &bindings)
            .unwrap();
        Self {
            host,
            world: room(),
            bindings,
            id,
            tick: 0,
        }
    }

    /// One tick: the world's hash and the mixer's fuel after it.
    fn step(&mut self) -> (u64, u64) {
        let report = self
            .host
            .tick(&mut self.world, &TickEnv::fixed(self.tick, DT));
        assert_eq!(report.faults, []);
        self.tick += 1;
        (self.world.state_hash().unwrap(), self.fuel())
    }

    fn fuel(&self) -> u64 {
        self.host.stats(self.id).unwrap().fuel_total
    }
}

#[test]
fn two_hosts_agree_for_10k_ticks() {
    let (mut a, mut b) = (Run::new(), Run::new());
    let mut hashes = std::collections::BTreeSet::new();
    for tick in 0..10_000 {
        let after = a.step();
        assert_eq!(after, b.step(), "tick {tick}");
        hashes.insert(after.0);
    }
    // The guest does something new each tick.
    assert!(hashes.len() > 9_900, "{}", hashes.len());
}

#[test]
fn results_match_the_golden() {
    let mut run = Run::new();
    let mut last = (0, 0);
    for _ in 0..2_000 {
        last = run.step();
    }
    assert_eq!(last, GOLDEN, "{:#x}, {}", last.0, last.1);
}

#[test]
fn another_module_or_a_reload_elsewhere_changes_nothing() {
    let (mut alone, mut busy) = (Run::new(), Run::new());
    let other = busy
        .host
        .load(
            &guest("endless_loop"),
            &manifest("other"),
            &everything(),
            &busy.bindings,
        )
        .unwrap();
    for tick in 0..300 {
        if tick == 100 {
            busy.host
                .reload(
                    other,
                    &guest("memory_bomb"),
                    &manifest("other"),
                    &grant(&[]),
                    &busy.bindings,
                )
                .unwrap_err();
            busy.host
                .reload(
                    other,
                    &guest("idle"),
                    &manifest("other"),
                    &everything(),
                    &busy.bindings,
                )
                .unwrap();
        }
        if tick == 200 {
            busy.host.unload(other).unwrap();
        }
        let env = TickEnv::fixed(tick, DT);
        alone.host.tick(&mut alone.world, &env);
        busy.host.tick(&mut busy.world, &env);
        assert_eq!(
            (alone.world.state_hash(), alone.fuel()),
            (busy.world.state_hash(), busy.fuel()),
            "tick {tick}"
        );
    }
}

#[test]
fn nans_are_canonical_both_ways() {
    let (mut rig, _) = Rig::with_guest(settings(), &guest("nans"));
    // A `dt` that is an odd NaN reaches the guest as the canonical one.
    let odd = f64::from_bits(0xfff8_0000_0000_0042);
    let report = rig.host.tick(&mut rig.world, &TickEnv::fixed(0, odd));
    assert_eq!(report.faults, []);
    assert_eq!(rig.level(), 4.0);
}

#[test]
fn wall_time_never_changes_results() {
    let (mut quick, mut slow) = (Run::new(), Run::new());
    for tick in 0..60 {
        if tick % 10 == 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
        let after = slow.step();
        assert_eq!(quick.step(), after, "tick {tick}");
    }
}
