//! VFX-21: the CPU frame of the effect world with the client's reserved slot table: an idle
//! frame and a 40-effect frame, each with 8,000 reserved slots (`VFX_SPAWNS_PER_FRAME_LIMIT`,
//! what `euc_client` reserves) and with 64, against the 0.35 ms CPU-per-frame target. A frame is
//! what the feature does on the CPU each step: `sync_ecs`, `plan_step` and `stats`.
//!
//! `cargo test -p euc_vfx --release --test bench -- --ignored`

use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, WorldPos};
use euc_vfx::{SpawnVfx, VfxSeed, VfxSettings, VfxSystem, VfxWorld};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A looping 600-a-second effect, like a muzzle smoke that keeps running.
const EFFECT: &str = "(version: 1, name: \"fire\", category: Impacts, bounds_m: 2.0, emitters: [\
    (name: \"e\", max_particles: 1024, modules: [SpawnRate(per_second: 600.0), \
    Lifetime(min_s: 1.0, max_s: 1.0), ShapeSphere(radius_m: 0.5)])])";

/// An effect world with `reserved` slots and `effects` running, warmed for a second.
fn world(reserved: u32, effects: u32) -> VfxWorld {
    let mut world = VfxWorld::new(VfxSettings::default());
    let system = world.load(&VfxSystem::from_ron(EFFECT).unwrap()).unwrap();
    world.reserve_instances(reserved);
    world.set_camera(at(0.0, 0.0));
    for i in 0..effects {
        world
            .spawn(SpawnVfx::new(
                system,
                at(f64::from(i % 8) * 3.0, f64::from(i / 8) * 3.0 + 5.0),
                VfxSeed(u64::from(i)),
            ))
            .unwrap();
    }
    for _ in 0..60 {
        world.plan_step();
    }
    world
}

fn frame(vfx: &mut VfxWorld, ecs: &World) -> u32 {
    vfx.sync_ecs(ecs);
    let jobs = vfx.plan_step();
    jobs.len() as u32 + vfx.stats().running
}

fn bench(name: &str, reserved: u32, effects: u32) {
    let _alone = euc_verify_harness::bench::exclusive();
    let ecs = World::new(WorldDesc::default());
    let mut vfx = world(reserved, effects);
    assert_eq!(vfx.stats().running, effects);
    let samples = euc_verify_harness::bench::measure(name, || frame(&mut vfx, &ecs));
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    println!(
        "{name}: {reserved} slots, {effects} effects: median {:.4} ms, p95 {:.4} ms",
        sorted[sorted.len() / 2],
        sorted[sorted.len() * 95 / 100]
    );
}

#[test]
#[ignore = "bench: cargo test -p euc_vfx --release --test bench -- --ignored"]
fn bench_reserved_idle() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_vfx::bench_reserved_idle", 8_000, 0);
    bench("euc_vfx::bench_reserved_idle_small", 64, 0);
}

#[test]
#[ignore = "bench: cargo test -p euc_vfx --release --test bench -- --ignored"]
fn bench_reserved_40_effects() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_vfx::bench_reserved_40_effects", 8_000, 40);
    bench("euc_vfx::bench_reserved_40_effects_small", 64, 40);
}
