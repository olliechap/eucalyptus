//! The editor rows of the terrain module's Performance budgets (TERR-26), as ignored
//! benchmarks on `forest_hero_document` (3 × 3 forest cells, the centre a 513² hero tile, with
//! its road and persistent foliage):
//! - `bench_brush_stroke`: `TerrainDocument::apply` of a stroke of radius 50 m, 32 dabs along
//!   40 m, on the hero tile (raise; `bench_brush_paint` paints, `bench_brush_dab` is one dab).
//!   Row: ≤ 8 ms.
//! - `bench_region_recook`: `TerrainDocument::recook` after one such stroke: the stale tiles and
//!   foliage lists. Row: ≤ 1 s (VT invalidation is the render side's, not in it).
//!
//! Run them by hand optimised:
//! `cargo test --release -p euc_terrain_cook --test bench_editor -- --ignored --nocapture`.

// A wall-clock benchmark of editor work, never sim code.
#![allow(clippy::disallowed_methods)]

use std::time::Instant;

use euc_terrain::{FoliageInstances, Terrain};
use euc_terrain_cook::forest::{forest_hero_document, FOREST_MEADOW};
use euc_terrain_cook::{BrushOp, BrushStroke, StrokeSample, TerrainDocument, TerrainEdit};
use euc_verify_harness::bench;

const SAMPLES: usize = 20;

/// A stroke of radius 50 m, 32 dabs along 40 m across the hero tile's centre.
fn stroke(doc: &TerrainDocument, op: BrushOp, strength: f32) -> TerrainEdit {
    dabs(doc, op, strength, 32)
}

/// A stroke of radius 50 m, `count` dabs along 40 m across the hero tile's centre.
fn dabs(doc: &TerrainDocument, op: BrushOp, strength: f32, count: u32) -> TerrainEdit {
    let hero = doc.sources().cells().nth(4).unwrap();
    assert_eq!(doc.sources().tile(hero).unwrap().resolution, 513);
    let b = hero.bounds(doc.grid());
    let (cx, cz) = ((b.min.0.x + b.max.0.x) * 0.5, (b.min.0.z + b.max.0.z) * 0.5);
    TerrainEdit::Stroke(BrushStroke {
        op,
        samples: (0..count)
            .map(|k| StrokeSample {
                x: cx - 20.0 + 40.0 * f64::from(k) / f64::from(count.max(2) - 1),
                z: cz,
                pressure: 0.8,
            })
            .collect(),
        radius_m: 50.0,
        falloff: 0.5,
        strength,
    })
}

/// Times `apply` of the stroke on a fresh copy of the document, `SAMPLES` times.
fn apply(name: &str, op: BrushOp, strength: f32, count: u32) {
    let doc = forest_hero_document();
    let edit = dabs(&doc, op, strength, count);
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..=SAMPLES {
        let mut fresh = doc.clone();
        let started = Instant::now();
        let receipt = fresh.apply(edit.clone()).expect("the stroke applies");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(!receipt.changed_cells.is_empty());
    }
    // The first run warms caches.
    samples.remove(0);
    bench::record(name, "ms", &samples);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_brush_stroke() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    apply("euc_terrain::bench_brush_stroke", BrushOp::Raise, 0.5, 32);
}

/// One dab: what each of a stroke's samples costs at radius 50 m.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_brush_dab() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    apply("euc_terrain::bench_brush_dab", BrushOp::Raise, 0.5, 1);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_brush_paint() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    apply(
        "euc_terrain::bench_brush_paint",
        BrushOp::Paint {
            layer: FOREST_MEADOW,
        },
        0.5,
        32,
    );
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_region_recook() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut doc = forest_hero_document();
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage)
        .expect("the world cooks");
    let edit = stroke(&doc, BrushOp::Raise, 0.5);
    let mut samples = Vec::with_capacity(SAMPLES);
    let mut cooked = (0, 0);
    for _ in 0..=SAMPLES {
        let mut fresh = doc.clone();
        let (mut t, mut f) = (terrain.clone(), foliage.clone());
        fresh.apply(edit.clone()).expect("the stroke applies");
        let started = Instant::now();
        let report = fresh.recook(&mut t, &mut f).expect("the region cooks");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        cooked = (report.tiles.len(), report.foliage.len());
    }
    samples.remove(0);
    bench::record("euc_terrain::bench_region_recook", "ms", &samples);
    println!(
        "one stroke on the hero tile re-cooks {} tiles and {} foliage lists",
        cooked.0, cooked.1
    );
    doc.apply(edit).unwrap();
}
