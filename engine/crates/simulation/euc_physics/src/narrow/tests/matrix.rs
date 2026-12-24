//! Every pair of shapes, both ways round, against the reference.

use super::epa::Unproven;
use super::reference::{judge, least_push, least_push_by_pieces, Judged, Ref};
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

/// A pair of kinds' own random numbers, so that more cases always include fewer. Stream 0 makes the
/// hulls.
fn stream(seed: u64, ka: usize, kb: usize) -> Rng {
    Rng::stream(seed, StreamId((1 + KINDS.len() * kb + ka) as u64))
}

/// How many of `count` overlap searches of a pair of kinds may stop at their step limit before their
/// bounds meet, and how far apart, in metres, the bounds may then be: a guard against regressions, set
/// by what these random matrices did, and no claim about other cases. In them only what was near a
/// cylinder's axis needed so many steps, with almost the same way out all round. Any shape can be put
/// there, and many then end early: `near_a_cylinders_axis_the_push_is_the_least_there_is`. All such
/// contacts are held to the same bars as the rest.
fn early(ka: usize, kb: usize, count: usize, inside: bool) -> (u64, f64) {
    let round = |k: usize| matches!(KINDS[k], "cylinder" | "capsule");
    let cylinder = [ka, kb].iter().any(|k| KINDS[*k] == "cylinder");
    let triangle = [ka, kb].iter().any(|k| KINDS[*k] == "triangle");
    let count = count as u64;
    if !cylinder {
        (0, 0.0)
    } else if round(ka) && round(kb) {
        if inside {
            (1 + count / 10, 5e-3)
        } else {
            (1 + count / 2000, 1e-3)
        }
    } else if triangle && inside {
        // A corner of it may be near the axis.
        (1 + count / 2000, 1e-3)
    } else {
        (0, 0.0)
    }
}

/// The worst of `count` random contacts of each pair of kinds with B's kind in `second`.
fn run(second: std::ops::Range<usize>, count: usize, origin: Vec3, seed: u64) {
    let hulls = hulls(&mut Rng::stream(seed, StreamId(0)));
    let mut failures = Vec::new();
    let mut ended_early = Vec::new();
    for kb in second {
        for (ka, name) in KINDS.iter().enumerate() {
            let mut rng = stream(seed, ka, kb);
            let mut worst = Judged::default();
            let mut unproven = Unproven::default();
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
                let ended = std::mem::take(&mut scratch.polytope.unproven);
                if ended.count > 0 {
                    println!(
                        "{name} {} #{case}: gap {:.3e}, bounds {:.1e} m apart; {j:?}",
                        KINDS[kb],
                        gap(&c),
                        ended.worst
                    );
                    unproven.count += 1;
                    unproven.worst = unproven.worst.max(ended.worst);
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
            println!(
                "{:>9} {:>9}: {found} contacts, {overlapping} overlapping; too wide {:.1e}, too narrow {:.1e}, points off {:.1e} m; {unproven:?}",
                name, KINDS[kb], worst.too_wide, worst.too_narrow, worst.off
            );
            let (most, widest) = early(ka, kb, count, false);
            if unproven.count > most || unproven.worst > widest {
                ended_early.push(format!("{name} {}: {unproven:?}", KINDS[kb]));
            }
        }
    }
    // Wrong answers first: a search that ends early may hide one.
    for f in failures.iter().take(8) {
        println!("{}", &f[..f.len().min(3000)]);
    }
    assert!(failures.is_empty(), "{} contacts are off", failures.len());
    assert!(
        ended_early.is_empty(),
        "overlap searches ended early: {ended_early:#?}"
    );
}

/// The gap: 1e-6 m, half of it `FACE_FIRST`. The points: the 1e-5 m the queries are held to (S4).
const GAP_BAR: f64 = 1e-6;
const POINT_BAR: f64 = 1e-5;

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
/// is, to rounding, also for round shapes on nearly the same axis, which have the same way out all round.
/// Where the kernel finds no contact the reference finds them apart.
#[test]
fn a_shape_deep_inside_another_is_pushed_all_the_way_out() {
    let hulls = hulls(&mut Rng::stream(7, StreamId(0)));
    let mut failures = Vec::new();
    for (kb, second) in KINDS.iter().enumerate() {
        for (ka, first) in KINDS.iter().enumerate() {
            let mut rng = stream(7, ka, kb);
            let mut worst = Judged::default();
            let mut unproven = Unproven::default();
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
                let ended = std::mem::take(&mut scratch.polytope.unproven);
                unproven.count += ended.count;
                unproven.worst = unproven.worst.max(ended.worst);
                if j.too_wide.max(j.too_narrow) > GAP_BAR || j.off > POINT_BAR {
                    failures.push(format!(
                        "{first} {second} #{case}: {j:?}, {ended:?}\n  {a:?} {at_a:?}\n  {b:?} {at_b:?}\n  {c:?}"
                    ));
                }
            }
            println!(
                "deep {first} {second}: {overlaps} of {cases} overlap; too wide {:.1e}, too narrow {:.1e}, points off {:.1e} m; {unproven:?}",
                worst.too_wide, worst.too_narrow, worst.off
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
            let (most, widest) = early(ka, kb, cases, true);
            if unproven.count > most || unproven.worst > widest {
                failures.push(format!(
                    "{first} {second}: searches ended early, {unproven:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A triangle with a corner 5 mm off a cylinder's axis: the ways out all round differ by that much alone,
/// and the search used to settle for one 1.1e-6 m over the least.
#[test]
fn a_corner_near_a_cylinders_axis_takes_the_shortest_way_out() {
    let a = Convex::Triangle([
        vec3(0.371_972_5, 0.359_410_23, 0.114_865_124),
        vec3(0.068_029_76, -0.041_529_357, 0.077_028_51),
        vec3(0.404_947_76, -0.447_180_57, 0.010_806_918),
    ]);
    let at_a = Placement {
        position: Vec3::ZERO,
        rotation: Quat {
            x: -0.000_200_342_07,
            y: 0.000_156_177_4,
            z: 9.551_678e-5,
            w: 0.999_999_94,
        },
    };
    let b = cylinder(0.886_245, 1.133_712_8);
    let at_b = at(0.065_977_43, 0.020_757_029, 0.072_222_73);
    let c = find(&a, &at_a, &b, &at_b, 0.0).unwrap();
    let place = |s, p| Ref::new(s, p, Vec3::ZERO);
    let j = judge(&place(&a, &at_a), &place(&b, &at_b), &c);
    assert!(j.too_wide.max(j.too_narrow) < 2e-7 && j.off < 2e-7, "{j:?}");
}

/// A regular prism about its `y` axis.
fn prism(sides: usize, half_height: f32, radius: f32) -> Hull {
    let mut corners = Vec::new();
    for i in 0..sides {
        let (sin, cos) = (TAU * i as f32 / sides as f32).sin_cos();
        for y in [-half_height, half_height] {
            corners.push(vec3(radius * cos, y, radius * sin));
        }
    }
    hull_of(&corners)
}

/// Something near a cylinder's axis has almost the same way out all round, with a low point for each of
/// its sides: every kind of shape, and prisms, from 1e-7 m to 0.02 m off the axis and 1e-6 to 0.3 rad off
/// parallel with it, both ways round. The bars are every other pair's, but for the gap of a cylinder with
/// a cylinder or a capsule, 1e-5 m, and of prisms of 21 to 127 sides, 1e-4 m until PHYS-09c.
#[test]
fn near_a_cylinders_axis_the_push_is_the_least_there_is() {
    let mut rng = Rng::stream(9, StreamId(0));
    let hulls = hulls(&mut rng);
    let prisms: Vec<Hull> = (3..=20)
        .map(|n| prism(n, between(&mut rng, 0.1, 1.2), between(&mut rng, 0.1, 1.2)))
        .collect();
    let wide: Vec<Hull> = (21..=127)
        .map(|n| prism(n, between(&mut rng, 0.1, 1.2), between(&mut rng, 0.1, 1.2)))
        .collect();
    let mut failures = Vec::new();
    for kind in 0..=KINDS.len() + 1 {
        let name = KINDS.get(kind).copied().unwrap_or(if kind == 7 {
            "prism"
        } else {
            "many-sided prism"
        });
        for first in [true, false] {
            let mut rng = Rng::stream(9, StreamId(1 + 2 * kind as u64 + u64::from(first)));
            let mut scratch = Scratch::new();
            let (cases, mut overlaps) = (count(60), 0);
            let mut worst = Judged::default();
            let mut unproven = Unproven::default();
            for case in 0..cases {
                let tall = if case % 4 == 0 { 0.3 } else { 1.0 };
                let round = cylinder(
                    tall * between(&mut rng, 0.8, 2.0),
                    between(&mut rng, 0.1, 1.2),
                );
                let other = match kind {
                    7 => Convex::Hull(&prisms[(rng.f32() * 18.0) as usize % 18]),
                    8 => Convex::Hull(&wide[(rng.f32() * 107.0) as usize % 107]),
                    _ => random_shape(&mut rng, kind, &hulls),
                };
                // Even in the exponent.
                let mut size = |low: f32, high: f32| low * (high / low).powf(rng.f32());
                let (offset, tilt) = (size(1e-7, 0.02), size(1e-6, 0.3));
                let place = Placement {
                    position: Vec3::ZERO,
                    rotation: random_turn(&mut rng),
                };
                let mut off = direction(&mut rng) * offset;
                let lean = Quat::from_axis_angle(direction(&mut rng), tilt);
                // A triangle's middle or a corner of it near the axis.
                if let Convex::Triangle([p, q, r]) = other {
                    let near = [p, (p + q + r) * (1.0 / 3.0)][case % 2];
                    off -= lean.rotate(near);
                }
                let other_at = Placement {
                    position: place.rotation.rotate(off),
                    rotation: place.rotation * lean,
                };
                let ((a, at_a), (b, at_b)) = if first {
                    ((round, place), (other, other_at))
                } else {
                    ((other, other_at), (round, place))
                };
                let (ra, rb) = (
                    Ref::new(&a, &at_a, Vec3::ZERO),
                    Ref::new(&b, &at_b, Vec3::ZERO),
                );
                let Some(c) = contact(&a, &at_a, &b, &at_b, 0.0, &mut scratch) else {
                    failures.push(format!(
                        "{name} #{case}: an overlap was missed\n  {a:?} {at_a:?}\n  {b:?} {at_b:?}"
                    ));
                    continue;
                };
                overlaps += 1;
                let j = judge(&ra, &rb, &c);
                // Searching every direction may stop short of the least the reference's pieces give, by
                // up to 5 mm here, and never finds less.
                if let Some(least) = least_push_by_pieces(&ra, &rb).filter(|_| case < 5) {
                    let below = least - least_push(&ra, &rb).0;
                    if below > 1e-9 && name != "cylinder" {
                        failures.push(format!("{name} #{case}: the reference is {below:e} over"));
                    }
                }
                worst.too_wide = worst.too_wide.max(j.too_wide);
                worst.too_narrow = worst.too_narrow.max(j.too_narrow);
                worst.off = worst.off.max(j.off);
                let ended = std::mem::take(&mut scratch.polytope.unproven);
                unproven.count += ended.count;
                unproven.worst = unproven.worst.max(ended.worst);
                let bar = match name {
                    "cylinder" | "capsule" => 1e-5,
                    "many-sided prism" => 1e-4,
                    _ => GAP_BAR,
                };
                if j.too_wide.max(j.too_narrow) > bar || j.off > POINT_BAR {
                    failures.push(format!(
                        "{name} #{case}, {offset:e} m and {tilt:e} rad off: {j:?}, {ended:?}\n  {a:?} {at_a:?}\n  {b:?} {at_b:?}\n  {c:?}"
                    ));
                }
            }
            println!(
                "near an axis, {name} {}: {overlaps} of {cases} overlap; too wide {:.1e}, too narrow {:.1e}, points off {:.1e} m; {unproven:?}",
                if first { "second" } else { "first" }, worst.too_wide, worst.too_narrow, worst.off
            );
        }
    }
    for f in failures.iter().take(8) {
        println!("{}", &f[..f.len().min(1500)]);
    }
    assert!(failures.is_empty(), "{} contacts are off", failures.len());
}
