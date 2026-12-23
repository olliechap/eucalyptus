//! Every pair of shapes, both ways round, against the reference.

use super::reference::{judge, Judged, Ref};
use super::*;

pub(super) const KINDS: [&str; 7] = [
    "ball", "capsule", "box", "cylinder", "triangle", "hull", "box hull",
];

/// Hulls live outside the shapes that borrow them.
pub(super) fn hulls(rng: &mut Rng) -> Vec<Hull> {
    let mut out: Vec<Hull> = (0..6)
        .map(|i| round_hull(rng, 8 + 3 * i, vec3(0.6, 0.9, 0.5)))
        .collect();
    out.push(box_hull(vec3(0.5, 0.5, 0.5)));
    out.push(box_hull(vec3(1.2, 0.2, 0.7)));
    out
}

pub(super) fn random_shape<'a>(rng: &mut Rng, kind: usize, hulls: &'a [Hull]) -> Convex<'a> {
    let mut size = || between(rng, 0.1, 1.2);
    match KINDS[kind] {
        "ball" => ball(size()),
        "capsule" => capsule(size(), size() * 0.5),
        "box" => boxed(size(), size(), size()),
        "cylinder" => cylinder(size(), size()),
        "triangle" => {
            let mut p = || vec3(size() - 0.6, size() - 0.6, size() - 0.6);
            Convex::Triangle([p(), p(), p()])
        }
        "hull" => Convex::Hull(&hulls[(between(rng, 0.0, 6.0) as usize).min(5)]),
        _ => Convex::Hull(&hulls[6 + usize::from(rng.f32() < 0.5)]),
    }
}

/// A turn: any at all, a quarter turn, or a hair off none.
fn random_turn(rng: &mut Rng) -> Quat {
    match (rng.f32() * 4.0) as u32 {
        0 => Quat::IDENTITY,
        1 => Quat::from_axis_angle(vec3(0.0, 0.0, 1.0), TAU / 4.0),
        2 => Quat::from_axis_angle(direction(rng), between(rng, 0.0, 1e-3)),
        _ => Quat::from_axis_angle(direction(rng), between(rng, 0.0, TAU)),
    }
}

/// Two shapes near touching: B's surface is `gap` or less from A's along some direction.
pub(super) fn random_pair(
    rng: &mut Rng,
    a: &Convex<'_>,
    b: &Convex<'_>,
    origin: Vec3,
) -> (Placement, Placement) {
    let at_a = Placement {
        position: origin,
        rotation: random_turn(rng),
    };
    let mut at_b = Placement {
        position: origin,
        rotation: random_turn(rng),
    };
    let square = rng.f32() < 0.4;
    let d = if square {
        [
            vec3(1.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
            vec3(0.0, 0.0, -1.0),
        ][(rng.f32() * 3.0) as usize % 3]
    } else {
        direction(rng)
    };
    // From a hair to a deep overlap, and as wide a gap.
    let gap = between(rng, 0.0, 1.0);
    let gap = gap * gap * gap * gap * 0.4 * if rng.f32() < 0.5 { -1.0 } else { 1.0 };
    let (ra, rb) = (Ref::new(a, &at_a, origin), Ref::new(b, &at_b, origin));
    let touch = super::reference::push(&ra, &rb, super::super::vec::V::of(d)) as f32;
    at_b.position = origin + d * (touch + gap);
    (at_a, at_b)
}

/// The worst of `count` random contacts of each pair of kinds with B's kind in `second`.
fn run(second: std::ops::Range<usize>, count: usize, origin: Vec3, seed: u64) {
    let mut rng = Rng::stream(seed, StreamId(0));
    let hulls = hulls(&mut rng);
    let mut failures = Vec::new();
    let mut unproven = 0;
    for kb in second {
        for (ka, name) in KINDS.iter().enumerate() {
            let mut worst = Judged::default();
            let (mut found, mut overlapping) = (0, 0);
            let mut scratch = Scratch::new();
            for case in 0..count {
                let a = random_shape(&mut rng, ka, &hulls);
                let b = random_shape(&mut rng, kb, &hulls);
                let (at_a, at_b) = random_pair(&mut rng, &a, &b, origin);
                let (ra, rb) = (Ref::new(&a, &at_a, origin), Ref::new(&b, &at_b, origin));
                let near = contact(&a, &at_a, &b, &at_b, PREDICTION, &mut scratch);
                let c = near
                    .or_else(|| contact(&a, &at_a, &b, &at_b, 100.0, &mut scratch))
                    .unwrap_or_else(|| panic!("nothing between {a:?} {at_a:?} and {b:?} {at_b:?}"));
                let j = judge(&ra, &rb, &c);
                // None within the prediction only when the nearest pair is past it.
                if near.is_some() != (gap(&c) <= PREDICTION) {
                    failures.push(format!("{} {} #{case}: missed", name, KINDS[kb]));
                }
                found += 1;
                overlapping += usize::from(j.overlapping);
                worst.too_wide = worst.too_wide.max(j.too_wide);
                worst.too_narrow = worst.too_narrow.max(j.too_narrow);
                worst.off = worst.off.max(j.off);
                if j.too_wide.max(j.too_narrow) > GAP_BAR || j.off > POINT_BAR {
                    failures.push(format!(
                        "{} {} #{case}: {j:?}\n  {a:?} {at_a:?}\n  {b:?} {at_b:?}\n  {c:?}",
                        name, KINDS[kb]
                    ));
                }
            }
            unproven += scratch.unproven().count;
            println!(
                "{:>9} {:>9}: {found} contacts, {overlapping} overlapping; too wide {:.1e}, too narrow {:.1e}, points off {:.1e} m; {:?}",
                name, KINDS[kb], worst.too_wide, worst.too_narrow, worst.off, scratch.unproven()
            );
        }
    }
    assert_eq!(unproven, 0, "overlap searches ended early");
    for f in failures.iter().take(8) {
        println!("{}", &f[..f.len().min(3000)]);
    }
    assert!(failures.is_empty(), "{} contacts are off", failures.len());
}

/// The gap: 1e-6 m, half of it `FACE_FIRST`. The points: the 1e-5 m the queries are held to (S4).
const GAP_BAR: f64 = 1e-6;
const POINT_BAR: f64 = 1e-5;
/// A cylinder nested in a cylinder or a capsule so deep that every way out is as short.
const NESTED_GAP_BAR: f64 = 1e-5;
const NESTED_POINT_BAR: f64 = 1e-3;

const PREDICTION: f32 = 0.1;

/// Cases a pair of kinds; `EUC_NARROW_CASES` asks for more.
pub(super) fn count(default: usize) -> usize {
    std::env::var("EUC_NARROW_CASES").map_or(default, |v| v.parse().unwrap())
}

#[test]
fn every_pair_matches_the_reference() {
    run(0..4, count(100), Vec3::ZERO, 1);
}

#[test]
fn every_pair_with_a_flat_or_cooked_shape_matches_the_reference() {
    run(4..7, count(100), Vec3::ZERO, 2);
}

#[test]
fn every_pair_a_kilometre_out_matches_the_reference() {
    run(0..4, count(100), vec3(-1000.0, 40.0, 1000.0), 3);
}

#[test]
fn every_flat_or_cooked_pair_a_kilometre_out_matches_the_reference() {
    run(4..7, count(100), vec3(1000.0, -300.0, 1000.0), 4);
}

/// One shape anywhere inside another, one centre on the other included. The push is the least there
/// is, to rounding, but for a cylinder and another or a capsule on nearly the same axis. They have the
/// same way out all round, so the search stops at its step limit with a coarse surface, and the point it
/// adds may be a little inside the shapes. Where the kernel finds no contact the reference finds them
/// apart.
#[test]
fn a_shape_deep_inside_another_is_pushed_all_the_way_out() {
    let mut rng = Rng::stream(7, StreamId(0));
    let hulls = hulls(&mut rng);
    let mut failures = Vec::new();
    for (kb, second) in KINDS.iter().enumerate() {
        for (ka, first) in KINDS.iter().enumerate() {
            let mut worst = Judged::default();
            let mut scratch = Scratch::new();
            let (cases, mut overlaps) = (count(40), 0);
            for case in 0..cases {
                let a = random_shape(&mut rng, ka, &hulls);
                let b = random_shape(&mut rng, kb, &hulls);
                let place = |p: Vec3, rotation| Placement {
                    position: p,
                    rotation,
                };
                let inside = direction(&mut rng) * (0.05 * (case % 4) as f32);
                let at_a = place(Vec3::ZERO, random_turn(&mut rng));
                let at_b = place(inside, random_turn(&mut rng));
                let (ra, rb) = (
                    Ref::new(&a, &at_a, Vec3::ZERO),
                    Ref::new(&b, &at_b, Vec3::ZERO),
                );
                let Some(c) = contact(&a, &at_a, &b, &at_b, 0.0, &mut scratch) else {
                    // The kernel's direction across the gap is a hint; that the plane square to it
                    // parts the two is the reference's own finding.
                    let apart =
                        contact(&a, &at_a, &b, &at_b, 100.0, &mut scratch).is_some_and(|c| {
                            let n = super::super::vec::V::of(c.normal).unit().unwrap();
                            super::reference::push(&ra, &rb, n) <= 0.0
                        });
                    if !apart {
                        failures.push(format!("{first} {second} #{case}: an overlap was missed"));
                    }
                    continue;
                };
                overlaps += 1;
                let j = judge(&ra, &rb, &c);
                worst.too_wide = worst.too_wide.max(j.too_wide);
                worst.too_narrow = worst.too_narrow.max(j.too_narrow);
                worst.off = worst.off.max(j.off);
            }
            println!(
                "deep {first} {second}: {overlaps} of {cases} overlap; too wide {:.1e}, too narrow {:.1e}, points off {:.1e} m; {:?}",
                worst.too_wide, worst.too_narrow, worst.off, scratch.unproven()
            );
            // Triangles, and shapes beside one, can lie clear of each other at these offsets.
            let least = match [first, second]
                .iter()
                .filter(|k| ***k == "triangle")
                .count()
            {
                0 => cases * 9 / 10,
                1 => cases / 2,
                _ => cases / 10,
            };
            if overlaps < least {
                failures.push(format!("{first} {second}: only {overlaps} overlaps"));
            }
            let round = |k: &str| k == "cylinder" || k == "capsule";
            let nested = round(first) && round(second) && (ka, kb) != (1, 1);
            let (gap_bar, point_bar) = if nested {
                (NESTED_GAP_BAR, NESTED_POINT_BAR)
            } else {
                (GAP_BAR, POINT_BAR)
            };
            let early = scratch.unproven().count > 0 && !nested;
            if worst.too_wide.max(worst.too_narrow) > gap_bar || worst.off > point_bar || early {
                failures.push(format!("{first} {second}: {worst:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
