//! PHYS-31's single-shape rows (D23 of `reviews/phys29-plan-review.md`): PHYS-30's cuboids,
//! hulls, round forms, vertical edges and lone triangle, the core's low end over each face, edge
//! and corner at core gaps below `CORE_EXACT_GAP` down to 1e-5 m, at offsets 0 and 500 m,
//! graded against the same `f64` references at PR 1's bars (0.1°, 2e-7 m; 5e-7 m on the lone
//! triangle). With PHYS-31's band off (`phys31`) these gaps take the whole capsule's query,
//! which misses them at edges and corners.

use super::phys30_rows::{box_rows, failures, triangle_rows, vertical_edge_rows};
use super::*;
use crate::query::CORE_EXACT_GAP;

/// Core gaps under `CORE_EXACT_GAP`, to 1e-5 m (D23's extension of PHYS-29's rows), at the
/// origin.
const BAND_GAPS: [f32; 6] = [CORE_EXACT_GAP - 1e-4, 1e-3, 3e-4, 1e-4, 3e-5, 1e-5];

/// 500 m out, the gaps the `f32` placement keeps outside the shape: it rounds the capsule's
/// position by about 3e-5 m there, so a gap under that can put the core inside, which is the
/// depenetration's case, not a closest-point row.
const FAR_GAPS: [f32; 4] = [CORE_EXACT_GAP - 1e-4, 1e-3, 3e-4, 1e-4];

const ORIGIN: [Vector; 1] = [Vector::ZERO];
const FAR: [Vector; 1] = [Vector::new(400.0, 0.0, -300.0)];

fn rows() -> Vec<(String, Worst)> {
    let mut rows = Vec::new();
    for (gaps, offsets, at) in [
        (&BAND_GAPS[..], &ORIGIN, "0 m"),
        (&FAR_GAPS[..], &FAR, "500 m"),
    ] {
        let mut some = box_rows(gaps, offsets);
        some.extend(vertical_edge_rows(gaps, offsets));
        some.extend(triangle_rows(gaps, offsets));
        rows.extend(
            some.into_iter()
                .map(|(label, w)| (format!("{label} at {at}"), w)),
        );
    }
    rows
}

#[test]
fn a_single_shape_is_exact_at_its_edges_and_corners_below_the_exact_gap() {
    let failed = failures(&rows());
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The same rows with PHYS-31's band off: the edge and corner rows miss, so the rows above test
/// PHYS-31's change.
#[cfg(feature = "test-faults")]
#[test]
fn with_the_band_off_the_edge_and_corner_rows_below_the_exact_gap_miss() {
    let rows = {
        let _band = crate::faults::band_off_guard();
        rows()
    };
    let failed = failures(&rows);
    assert!(
        failed.iter().any(|f| f.contains("edge")) && failed.iter().any(|f| f.contains("corner")),
        "{failed:#?}"
    );
}

#[test]
#[ignore = "a measurement: cargo test -p euc_physics --features test-faults --lib phys31_rows_table -- --ignored --nocapture"]
fn phys31_rows_table() {
    #[cfg(feature = "test-faults")]
    let runs = [false, true];
    #[cfg(not(feature = "test-faults"))]
    let runs = [false];
    for old in runs {
        #[cfg(feature = "test-faults")]
        let was = crate::faults::set_band_off(old);
        println!("band {}", if old { "off" } else { "on" });
        println!("row | cases | missed | worst normal (°) | worst |dist| (m)");
        for (label, w) in rows() {
            println!(
                "{label} | {} | {} | {:.4} | {:.2e}",
                w.cases, w.missed, w.deg, w.dist
            );
        }
        #[cfg(feature = "test-faults")]
        crate::faults::set_band_off(was);
    }
}
