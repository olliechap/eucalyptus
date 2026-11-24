//! `bench_sphere_query`: a 50 m sphere query in a dense city (WPART-12). The world partition
//! spec's budget is a 4 µs target and a 10 µs hard limit per query; the perf gate judges the
//! samples this records. Run it by hand optimised:
//! `cargo test --release -p euc_world --test bench_sphere_query -- --ignored --nocapture`.
//!
//! The city: a 2,048 m square of 256 streaming cells with 600 entities in each (153,600 in
//! all): 70% props, 20% people, 8% vehicles and 2% buildings, each kind with its own mask bit.
//! A query is for people and vehicles, what gameplay, AI and replication ask for around a
//! point; the test beside the bench says how many it returns.

// The bench times itself: it reports microseconds per query from batches of 1,000.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_ecs::Entity;
use euc_math::{DAabb, DVec3, Rng, StreamId, WorldPos};
use euc_world::{GridDesc, QueryMask, SpatialIndex, SpatialQuery};

const CITY_HALF_M: f64 = 1_024.0;
const ENTITIES: u32 = 256 * 600;
const QUERIES: usize = 1_000;
const RADIUS_M: f32 = 50.0;

const PROP: QueryMask = QueryMask::bit(0);
const PERSON: QueryMask = QueryMask::bit(1);
const VEHICLE: QueryMask = QueryMask::bit(2);
const BUILDING: QueryMask = QueryMask::bit(3);

fn city() -> SpatialIndex {
    let grid = GridDesc::default();
    let mut index = SpatialIndex::new(grid).unwrap();
    let mut rng = Rng::stream(1, StreamId::from_name("bench_sphere_query"));
    let mut entries: Vec<(u64, Entity, DAabb, QueryMask)> = (0..ENTITIES)
        .map(|i| {
            let (mask, half, height) = match rng.range_u32(0..100) {
                0..=69 => (PROP, 0.2 + rng.f64() * 1.3, 0.5 + rng.f64() * 3.0),
                70..=89 => (PERSON, 0.4, 0.9),
                90..=97 => (VEHICLE, 1.0 + rng.f64() * 1.5, 0.8),
                _ => (BUILDING, 10.0 + rng.f64() * 20.0, 10.0 + rng.f64() * 60.0),
            };
            let centre = WorldPos(DVec3::new(
                (rng.f64() * 2.0 - 1.0) * CITY_HALF_M,
                height,
                (rng.f64() * 2.0 - 1.0) * CITY_HALF_M,
            ));
            let bounds = DAabb::from_center_half_extents(centre, DVec3::new(half, height, half));
            let entity = Entity::from_bits((1u64 << 32) | u64::from(i)).unwrap();
            (grid.assign(bounds).cell.morton_key(), entity, bounds, mask)
        })
        .collect();
    // Entities arrive as their streaming cells activate: one cell's worth at a time, cells in
    // the manifest's order.
    entries.sort_by_key(|e| (e.0, e.1.to_bits()));
    for (_, entity, bounds, mask) in entries {
        index.insert(entity, bounds, mask);
    }
    index
}

fn centres() -> Vec<WorldPos> {
    let mut rng = Rng::stream(2, StreamId::from_name("bench_sphere_query"));
    let reach = CITY_HALF_M - f64::from(RADIUS_M);
    (0..QUERIES)
        .map(|_| {
            WorldPos(DVec3::new(
                (rng.f64() * 2.0 - 1.0) * reach,
                1.5,
                (rng.f64() * 2.0 - 1.0) * reach,
            ))
        })
        .collect()
}

/// Runs every query and returns how many entities they found in all.
fn run(
    index: &SpatialIndex,
    centres: &[WorldPos],
    filter: QueryMask,
    out: &mut Vec<Entity>,
) -> usize {
    let mut found = 0;
    for &centre in centres {
        index.entities_in_sphere(centre, RADIUS_M, filter, out);
        found += out.len();
    }
    found
}

#[test]
fn the_bench_city_is_dense() {
    let index = city();
    let centres = centres();
    let mut out = Vec::new();
    // 153,600 entities over 4.19 km²: a 50 m sphere at street level holds about 290 of them,
    // about 80 of them people and vehicles.
    let all = run(&index, &centres[..100], QueryMask::ALL, &mut out) / 100;
    let moving = run(&index, &centres[..100], PERSON.union(VEHICLE), &mut out) / 100;
    assert!((250..350).contains(&all), "{all}");
    assert!((65..100).contains(&moving), "{moving}");
    assert_eq!(index.stats().outliers, 0);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_sphere_query() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let index = city();
    let centres = centres();
    let mut out = Vec::with_capacity(1_024);
    let filter = PERSON.union(VEHICLE);
    std::hint::black_box(run(&index, &centres, filter, &mut out));
    let per_query_us = |filter: QueryMask, out: &mut Vec<Entity>| -> Vec<f64> {
        (0..euc_verify_harness::bench::sample_count())
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(run(&index, &centres, filter, out));
                started.elapsed().as_secs_f64() * 1.0e6 / QUERIES as f64
            })
            .collect()
    };
    let samples = per_query_us(filter, &mut out);
    euc_verify_harness::bench::record("euc_world::bench_sphere_query", "µs", &samples);
    // For people: the same query with no filter, which returns every prop too.
    let mut unfiltered = per_query_us(QueryMask::ALL, &mut out);
    unfiltered.sort_by(f64::total_cmp);
    println!(
        "unfiltered (about 290 results): median {:.4} µs",
        unfiltered[unfiltered.len() / 2]
    );
}
