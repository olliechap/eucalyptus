//! Point distributions (MATH-10): Poisson-disc sampling.
//!
//! [`poisson_disc`] is Bridson's algorithm (*Fast Poisson Disk Sampling in Arbitrary Dimensions*,
//! 2007): a background grid of `r / √2` cells holds at most one point each, so a candidate is
//! checked against the 5 × 5 cells around it. Candidates are drawn in the annulus `[r, 2r]` by
//! rejection from its bounding square, which needs only `+ - * /` and no `sin`, `cos` or `sqrt`,
//! so the same `Rng` stream gives bit-identical points on every platform, strict mode or not.

use std::ops::Range;

use crate::{Rng, Vec2};

/// The most cells the background grid may have: `(width / cell) × (height / cell)`, at four
/// bytes each, so 64 MiB. A `min_distance` that small for its bounds panics instead of exhausting
/// memory.
pub const MAX_POISSON_CELLS: usize = 1 << 24;

/// Draws per candidate when sampling the annulus from its square. Each draw lands in the annulus
/// with probability 3π/16 (about 0.59), so 32 all missing happens about once in 10¹².
const ANNULUS_DRAWS: u32 = 32;

/// Points in `bounds` (min inclusive, max exclusive) no two closer than `min_distance`, with
/// Bridson's algorithm. Each active point tries up to `max_tries` candidates (Bridson uses 30)
/// before it retires. `accept` filters every point, the first included, for masks such as water
/// or roads; a rejected candidate counts as a failed try.
///
/// The first point is drawn uniformly in `bounds`, taking up to `max_tries` draws to find one
/// `accept` takes. The pattern then grows outwards from it, so an accepted region the growth
/// cannot reach (an island cut off by a mask wider than `2 × min_distance`) gets no points.
///
/// Points are returned in generation order: the same `rng` state, inputs and `accept` give the
/// same points on every platform. Empty bounds, a `min_distance` that is not finite and positive,
/// or `max_tries` of 0 give no points.
///
/// # Panics
///
/// When the background grid would need more than [`MAX_POISSON_CELLS`] cells.
pub fn poisson_disc(
    rng: &mut Rng,
    bounds: Range<Vec2>,
    min_distance: f32,
    max_tries: u32,
    mut accept: impl FnMut(Vec2) -> bool,
) -> Vec<Vec2> {
    let (min, max) = (bounds.start, bounds.end);
    let size = max - min;
    let usable = |v: f32| v.is_finite() && v > 0.0;
    if !usable(min_distance) || !usable(size.x) || !usable(size.y) || max_tries == 0 {
        return Vec::new();
    }
    let r = min_distance;
    let r2 = r * r;
    let cell = r / std::f32::consts::SQRT_2;
    let cols = (size.x / cell).ceil().max(1.0);
    let rows = (size.y / cell).ceil().max(1.0);
    assert!(
        f64::from(cols) * f64::from(rows) <= MAX_POISSON_CELLS as f64,
        "poisson_disc: a min_distance of {r} over {size:?} needs {cols} x {rows} grid cells, more \
         than {MAX_POISSON_CELLS}"
    );
    let (cols, rows) = (cols as usize, rows as usize);
    let cell_of = |p: Vec2| -> (usize, usize) {
        let cx = (((p.x - min.x) / cell) as usize).min(cols - 1);
        let cy = (((p.y - min.y) / cell) as usize).min(rows - 1);
        (cx, cy)
    };
    let inside = |p: Vec2| p.x >= min.x && p.x < max.x && p.y >= min.y && p.y < max.y;

    // Index + 1 of the point in each cell, 0 for none.
    let mut grid = vec![0u32; cols * rows];
    let mut points: Vec<Vec2> = Vec::new();
    let mut active: Vec<u32> = Vec::new();

    let place = |p: Vec2, grid: &mut [u32], points: &mut Vec<Vec2>, active: &mut Vec<u32>| {
        let (cx, cy) = cell_of(p);
        active.push(points.len() as u32);
        points.push(p);
        grid[cy * cols + cx] = points.len() as u32;
    };

    for _ in 0..max_tries {
        let p = Vec2::new(min.x + rng.f32() * size.x, min.y + rng.f32() * size.y);
        // `min + f32 * size` can round up to `max`.
        if inside(p) && accept(p) {
            place(p, &mut grid, &mut points, &mut active);
            break;
        }
    }

    while !active.is_empty() {
        let slot = rng.range_u32(0..active.len() as u32) as usize;
        let centre = points[active[slot] as usize];
        let mut placed = false;
        for _ in 0..max_tries {
            let Some(offset) = annulus_offset(rng, r, r2) else {
                continue;
            };
            let p = centre + offset;
            if !inside(p) || !clear(&grid, &points, cols, rows, cell_of(p), p, r2) || !accept(p) {
                continue;
            }
            place(p, &mut grid, &mut points, &mut active);
            placed = true;
            break;
        }
        if !placed {
            active.swap_remove(slot);
        }
    }
    points
}

/// An offset with length in `[r, 2r]`, drawn uniformly from the square `[-2r, 2r)²` and kept if it
/// lands in the annulus. Squared lengths only, so no `sqrt`.
fn annulus_offset(rng: &mut Rng, r: f32, r2: f32) -> Option<Vec2> {
    for _ in 0..ANNULUS_DRAWS {
        let d = Vec2::new((rng.f32() * 4.0 - 2.0) * r, (rng.f32() * 4.0 - 2.0) * r);
        let d2 = d.length_squared();
        if d2 >= r2 && d2 <= 4.0 * r2 {
            return Some(d);
        }
    }
    None
}

/// True when no point in the 5 × 5 cells round `(cx, cy)` is closer to `p` than `r`.
fn clear(
    grid: &[u32],
    points: &[Vec2],
    cols: usize,
    rows: usize,
    (cx, cy): (usize, usize),
    p: Vec2,
    r2: f32,
) -> bool {
    for y in cy.saturating_sub(2)..(cy + 3).min(rows) {
        for x in cx.saturating_sub(2)..(cx + 3).min(cols) {
            let index = grid[y * cols + x];
            if index != 0 && points[index as usize - 1].distance_squared(p) < r2 {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StreamId;

    const BOUNDS: Range<Vec2> = Vec2::new(-10.0, 5.0)..Vec2::new(30.0, 25.0);

    fn sample(seed: u64, r: f32, accept: impl FnMut(Vec2) -> bool) -> Vec<Vec2> {
        let mut rng = Rng::stream(seed, StreamId(7));
        poisson_disc(&mut rng, BOUNDS, r, 30, accept)
    }

    #[test]
    fn points_are_apart_inside_and_accepted() {
        let water = |p: Vec2| p.distance(Vec2::new(10.0, 15.0)) < 4.0;
        for seed in 0..8 {
            let points = sample(seed, 1.5, |p| !water(p));
            assert!(points.len() > 100, "seed {seed}: {}", points.len());
            for (i, a) in points.iter().enumerate() {
                assert!(a.x >= BOUNDS.start.x && a.x < BOUNDS.end.x, "{a:?}");
                assert!(a.y >= BOUNDS.start.y && a.y < BOUNDS.end.y, "{a:?}");
                assert!(!water(*a), "{a:?}");
                for b in &points[i + 1..] {
                    assert!(a.distance(*b) >= 1.5, "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_points() {
        let a = sample(42, 1.0, |_| true);
        let b = sample(42, 1.0, |_| true);
        let bits = |v: &[Vec2]| -> Vec<(u32, u32)> {
            v.iter().map(|p| (p.x.to_bits(), p.y.to_bits())).collect()
        };
        assert_eq!(bits(&a), bits(&b));
        assert_ne!(bits(&a), bits(&sample(43, 1.0, |_| true)));
        // Pinned so a change to the order of draws shows up.
        assert_eq!(a.len(), GOLDEN_COUNT, "count");
        assert_eq!(bits(&a[..3]), GOLDEN_FIRST, "first points");
    }

    const GOLDEN_COUNT: usize = 512;
    const GOLDEN_FIRST: [(u32, u32); 3] = [
        (1098603848, 1090949894),
        (1099705570, 1091140398),
        (1098252786, 1092053195),
    ];

    #[test]
    fn no_empty_disc_of_twice_the_distance() {
        let r = 1.0;
        let points = sample(9, r, |_| true);
        // Probe a fine grid of disc centres whose 2r discs lie inside the bounds.
        let step = 0.1;
        let mut y = BOUNDS.start.y + 2.0 * r;
        while y <= BOUNDS.end.y - 2.0 * r {
            let mut x = BOUNDS.start.x + 2.0 * r;
            while x <= BOUNDS.end.x - 2.0 * r {
                let c = Vec2::new(x, y);
                assert!(
                    points.iter().any(|p| p.distance(c) < 2.0 * r),
                    "empty disc at {c:?}"
                );
                x += step;
            }
            y += step;
        }
    }

    #[test]
    fn degenerate_inputs_give_no_points() {
        let mut rng = Rng::stream(1, StreamId(1));
        let unit = Vec2::ZERO..Vec2::ONE;
        assert!(poisson_disc(&mut rng, unit.clone(), 0.0, 30, |_| true).is_empty());
        assert!(poisson_disc(&mut rng, unit.clone(), f32::NAN, 30, |_| true).is_empty());
        assert!(poisson_disc(&mut rng, unit.clone(), 0.1, 0, |_| true).is_empty());
        assert!(poisson_disc(&mut rng, Vec2::ONE..Vec2::ZERO, 0.1, 30, |_| true).is_empty());
        assert!(poisson_disc(&mut rng, unit.clone(), 0.1, 30, |_| false).is_empty());
        // A distance wider than the bounds still places the first point.
        assert_eq!(poisson_disc(&mut rng, unit, 5.0, 30, |_| true).len(), 1);
    }

    #[test]
    #[should_panic(expected = "grid cells")]
    fn a_grid_too_large_panics() {
        let mut rng = Rng::stream(1, StreamId(1));
        let _ = poisson_disc(&mut rng, Vec2::ZERO..Vec2::splat(1e6), 1e-3, 30, |_| true);
    }
}
