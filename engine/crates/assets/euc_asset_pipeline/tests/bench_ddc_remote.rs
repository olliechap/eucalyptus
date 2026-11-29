//! `bench_ddc_remote_batch`: the derived-data cache's batched lookup of 1,000 keys against a
//! remote cache (APIPE-22), on the loopback server. The budget row is "DDC remote lookup,
//! batched 1k keys, same region": loopback stands in for a same-region store, so this measures
//! the client (signing aside), its pipelining and the cache's bookkeeping, not a network.

use std::sync::Arc;
use std::time::Duration;

use euc_asset_pipeline::ddc::{CacheKey, DerivedDataCache};
use euc_ddc_remote::loopback::LoopbackServer;
use euc_ddc_remote::{open_shared, RemoteEnv, RemoteOptions};

/// The budget's hard limit, seconds (asset-pipeline spec, "Performance budgets").
const HARD_LIMIT_S: f64 = 0.060;

fn key(n: u32) -> CacheKey {
    CacheKey::builder("bench-remote", 1)
        .input("n", &n.to_le_bytes())
        .finish()
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods)] // Times the lookup on the wall clock; not sim code.
fn bench_ddc_remote_batch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let server = LoopbackServer::start();
    server.set_logging(false);
    let keys: Vec<CacheKey> = (0..1000).map(key).collect();
    for k in keys.iter().step_by(2) {
        let hex = k.to_hex();
        server.set_object(&format!("/ddc/v1/entries/{}/{hex}", &hex[..2]), vec![0; 64]);
    }
    let dir = euc_verify_harness::scratch_dir("bench-ddc-remote");
    let options = RemoteOptions {
        timeout: Duration::from_secs(5),
        ..RemoteOptions::default()
    };
    let shared = open_shared(
        &server.url("/ddc"),
        dir.path(),
        false,
        &options,
        &RemoteEnv::default(),
    )
    .unwrap()
    .unwrap();
    let ddc = DerivedDataCache::open(&dir.path().join("local"), 1 << 30)
        .unwrap()
        .with_shared(Arc::clone(&shared), false);
    // Warm: the connections are open, as in a cook that has started.
    assert_eq!(ddc.lookup_shared(&keys), 500);
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count().clamp(5, 20))
        .map(|_| {
            let start = std::time::Instant::now();
            let hits = ddc.lookup_shared(&keys);
            let took = start.elapsed().as_secs_f64();
            assert_eq!(hits, 500);
            took
        })
        .collect();
    assert_eq!(ddc.stats().shared_errors, 0);
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    println!(
        "bench_ddc_remote_batch: median {:.2} ms over {} samples",
        median * 1000.0,
        sorted.len()
    );
    assert!(
        median <= HARD_LIMIT_S,
        "median {median} s is over the {HARD_LIMIT_S} s hard limit"
    );
    euc_verify_harness::bench::record("euc_asset_pipeline::bench_ddc_remote_batch", "s", &samples);
}
