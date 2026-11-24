//! Cook throughput of the cluster builder (GEOM-14): source triangles built a second with the
//! groups of each level spread over every core, the `bench_cluster_cook` row of the module's
//! budgets ("≥ 1M source tris/s per 16-core node"). `bench_*` tests are ignored; the perf gate
//! runs them with `--ignored bench_`. The row is per 16-core node, so a machine with fewer
//! cores records nothing and prints what it measured.

// A benchmark reads the clock; the builder it times does not.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::time::Instant;

use euc_geometry_build::{
    build_cluster_mesh, build_cluster_mesh_with, ClusterBuildSettings, GroupMap, GroupOutput,
    SourceMesh,
};

/// Spreads a level's groups over `threads` scoped threads, results in order.
struct Threads(usize);

impl GroupMap for Threads {
    fn map(&self, count: usize, f: &(dyn Fn(usize) -> GroupOutput + Sync)) -> Vec<GroupOutput> {
        let threads = self.0.clamp(1, count.max(1));
        let chunk = count.div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..count)
                .step_by(chunk)
                .map(|start| {
                    scope.spawn(move || {
                        (start..(start + chunk).min(count))
                            .map(f)
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("a group thread panicked"))
                .collect()
        })
    }
}

/// A lumpy sphere of `rings × sides` quads.
fn rock(rings: u32, sides: u32) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    for ring in 0..=rings {
        let theta = ring as f32 / rings as f32 * std::f32::consts::PI;
        for side in 0..=sides {
            let phi = side as f32 / sides as f32 * std::f32::consts::TAU;
            let r = 1.0
                + 0.08 * (3.0 * theta).sin() * (5.0 * phi).cos()
                + 0.02 * (17.0 * theta + 13.0 * phi).sin();
            let n = [
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            ];
            mesh.positions.push(n.map(|c| c * r));
            mesh.normals.push(n);
        }
    }
    let row = sides + 1;
    for ring in 0..rings {
        for side in 0..sides {
            let a = ring * row + side;
            mesh.indices
                .extend([a, a + row, a + 1, a + 1, a + row, a + row + 1]);
        }
    }
    mesh
}

/// Millions of source triangles built a second, over `runs` builds of a million-triangle rock.
fn throughput(threads: usize, runs: usize) -> Vec<f64> {
    let mesh = rock(500, 1000);
    let triangles = mesh.indices.len() as f64 / 3.0;
    (0..runs)
        .map(|_| {
            let started = Instant::now();
            build_cluster_mesh_with(&mesh, &ClusterBuildSettings::default(), &Threads(threads))
                .unwrap();
            triangles / started.elapsed().as_secs_f64() / 1e6
        })
        .collect()
}

#[test]
#[ignore = "a benchmark"]
fn bench_cluster_cook() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    if cores < 16 {
        let measured = throughput(cores, 1);
        println!(
            "euc_geometry_build::bench_cluster_cook: not measured: {cores} cores, not 16 \
             ({:.2} M tris/s here)",
            measured[0]
        );
        return;
    }
    let samples = throughput(16, euc_verify_harness::bench::sample_count().min(5));
    euc_verify_harness::bench::record(
        "euc_geometry_build::bench_cluster_cook",
        "Mtris/s",
        &samples,
    );
}

#[test]
fn threads_build_the_same_bytes_as_one() {
    let mesh = rock(60, 90);
    let settings = ClusterBuildSettings::default();
    let (serial, stats) = build_cluster_mesh(&mesh, &settings).unwrap();
    for threads in [2, 3, 7] {
        let (spread, spread_stats) =
            build_cluster_mesh_with(&mesh, &settings, &Threads(threads)).unwrap();
        assert_eq!(
            euc_geometry_format::encode(&spread),
            euc_geometry_format::encode(&serial),
            "{threads} threads"
        );
        assert_eq!(spread_stats, stats);
    }
}
