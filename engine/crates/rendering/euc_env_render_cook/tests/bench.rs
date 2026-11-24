//! The cloud noise cook's bench (ENV-21): `bench_cloud_noise_cook`, the environment spec's
//! budget row for making the set on four workers outside the cache, filed under the module's
//! first crate, `euc_env_render`. Run it optimised:
//! `cargo test --release -p euc_env_render_cook --test bench -- --ignored --nocapture`.

use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_env_render_cook::{CloudNoiseCooker, CloudNoiseRecipe};
use euc_verify_harness::bench;

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_cloud_noise_cook() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let dir = std::env::temp_dir().join(format!("euc-cloud-noise-bench-{}", std::process::id()));
    let mut run = 0u32;
    let per_cook_ms = bench::measure("euc_env_render_cook::cloud_noise_x1", || {
        // A fresh cache each run, so every run cooks.
        run += 1;
        let at = dir.join(run.to_string());
        let runner = StepRunner::new(Arc::new(DerivedDataCache::open(&at, 1 << 32).unwrap()))
            .with_workers(4);
        let cook = CloudNoiseCooker { runner: &runner }
            .cook(&CloudNoiseRecipe::engine())
            .unwrap();
        assert!(!cook.cache_hit);
        cook.bytes.len()
    });
    let per_cook_s: Vec<f64> = per_cook_ms.iter().map(|ms| ms / 1000.0).collect();
    bench::record("euc_env_render::bench_cloud_noise_cook", "s", &per_cook_s);
    let _ = std::fs::remove_dir_all(&dir);
}
