//! DIAG-09: the metric benches the perf gate reads for the budget rows in
//! `verify/baselines/reference/euc_diagnostics.json` (diagnostics spec, Performance budgets):
//! `cargo test --release -p euc_diagnostics --test bench -- --ignored bench_`. Each records its
//! samples through `euc_verify_harness::bench`; the reference-machine numbers are a person's run.
//! DIAG-10: `bench_counter_inc` and `bench_histogram` record through a `MetricRecorder`, the hot
//! path the budget rows name; `bench_record_keyed` times the keyed `Metrics::record` and has no
//! budget row.
// A benchmark reads the wall clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::sync::{Arc, Barrier};
use std::time::Instant;

use euc_diagnostics::{MetricDesc, MetricKey, MetricRecorder, MetricRegistry, Metrics};
use euc_verify_harness::bench;

/// Records a sample takes in each timed batch: enough that the clock's own cost disappears.
const BATCH: u64 = 200_000;

fn bench_name(name: &str) -> String {
    format!("{}::{name}", env!("CARGO_PKG_NAME"))
}

/// A registry of `n` histogram metrics and their keys.
fn keys(n: usize) -> (MetricRegistry, Vec<MetricKey>) {
    let registry = MetricRegistry::new();
    let names: Vec<&'static str> = (0..n)
        .map(|i| &*Box::leak(format!("euc.bench.metric_{i}").into_boxed_str()))
        .collect();
    for name in &names {
        registry
            .register(MetricDesc::histogram(name, "us", "A bench metric"))
            .unwrap();
    }
    let keys = names.iter().map(|n| registry.key(n).unwrap()).collect();
    (registry, keys)
}

/// Nanoseconds per call of `record` over [`BATCH`] calls, one sample a batch.
fn per_record(
    mut record: impl FnMut(MetricKey, f64),
    mut value: impl FnMut(u64) -> (MetricKey, f64),
) -> Vec<f64> {
    (0..bench::sample_count())
        .map(|_| {
            let started = Instant::now();
            for i in 0..BATCH {
                let (key, v) = value(i);
                record(key, std::hint::black_box(v));
            }
            started.elapsed().as_nanos() as f64 / BATCH as f64
        })
        .collect()
}

/// Through the recorder, the hot path.
fn through(recorder: &MetricRecorder) -> impl FnMut(MetricKey, f64) + '_ {
    |key, v| recorder.record(key, v)
}

/// Counter increment: a `MetricRecorder::record` of 1 (DIAG-10).
#[test]
#[ignore = "a benchmark"]
fn bench_counter_inc() {
    let _alone = bench::exclusive();
    let (_registry, keys) = keys(1);
    let metrics = Metrics::new();
    let recorder = metrics.recorder();
    recorder.record(keys[0], 1.0);
    let samples = per_record(through(&recorder), |_| (keys[0], 1.0));
    bench::record(&bench_name("bench_counter_inc"), "ns", &samples);
    metrics.merge();
    assert!(metrics.recorded(keys[0]).count > BATCH);
}

/// The keyed `Metrics::record` of 1 on a thread whose shard exists, for tools. No budget row.
#[test]
#[ignore = "a benchmark"]
fn bench_record_keyed() {
    let _alone = bench::exclusive();
    let (_registry, keys) = keys(1);
    let metrics = Metrics::new();
    metrics.record(keys[0], 1.0);
    let samples = per_record(|key, v| metrics.record(key, v), |_| (keys[0], 1.0));
    bench::record(&bench_name("bench_record_keyed"), "ns", &samples);
    metrics.merge();
    assert!(metrics.recorded(keys[0]).count > BATCH);
}

/// Histogram record: values spread over every bucket and 32 histograms, through a
/// `MetricRecorder` (DIAG-10).
#[test]
#[ignore = "a benchmark"]
fn bench_histogram() {
    let _alone = bench::exclusive();
    let (_registry, keys) = keys(32);
    let metrics = Metrics::new();
    let recorder = metrics.recorder();
    for key in &keys {
        recorder.record(*key, 0.0);
    }
    let samples = per_record(through(&recorder), |i| {
        (keys[(i % 32) as usize], ((i * 7919) % 2_000) as f64 / 10.0)
    });
    bench::record(&bench_name("bench_histogram"), "ns", &samples);
}

/// The frame-end aggregate: `Metrics::merge` over 14 workers' shards, each holding a sample in
/// every one of 1,024 keys (32 of them used as histograms with spread values).
#[test]
#[ignore = "a benchmark"]
fn bench_aggregate() {
    let _alone = bench::exclusive();
    const WORKERS: usize = 14;
    let (_registry, keys) = keys(1_024);
    let keys = Arc::new(keys);
    let metrics = Arc::new(Metrics::new());
    // The workers record and then stay alive, so their shards stay live while merges run.
    let recorded = Arc::new(Barrier::new(WORKERS + 1));
    let done = Arc::new(Barrier::new(WORKERS + 1));
    let workers: Vec<_> = (0..WORKERS)
        .map(|w| {
            let (keys, metrics) = (Arc::clone(&keys), Arc::clone(&metrics));
            let (recorded, done) = (Arc::clone(&recorded), Arc::clone(&done));
            std::thread::spawn(move || {
                for (i, key) in keys.iter().enumerate() {
                    let value = if i < 32 { (w * 37 + i) as f64 } else { 1.0 };
                    metrics.record(*key, value);
                }
                recorded.wait();
                done.wait();
            })
        })
        .collect();
    recorded.wait();
    let samples = bench::measure(&bench_name("bench_aggregate"), || metrics.merge());
    done.wait();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(metrics.recorded(keys[0]).count, WORKERS as u64);
    assert_eq!(samples.len(), bench::sample_count());
}

/// The benches' fixtures, run once each in `cargo test`, so they cannot rot unseen.
#[test]
fn the_bench_fixtures_record_what_they_say() {
    let (_registry, keys) = keys(1_024);
    let metrics = Metrics::new();
    for (i, key) in keys.iter().enumerate() {
        metrics.record(*key, i as f64);
    }
    let recorder = metrics.recorder();
    recorder.record(keys[1_023], 1.0);
    metrics.merge();
    assert_eq!(metrics.recorded(keys[1_023]).count, 2);
    assert_eq!(metrics.recorded(keys[1_023]).sum, 1_024.0);
}
