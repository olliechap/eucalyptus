//! What a pair keeps from tick to tick, and what the registry shares.

use euc_math::{Rng, StreamId};
use rapier3d::parry::shape::SharedShape;

use super::*;

fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn between(rng: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * rng.f32()
}

fn cuboid(x: f32, y: f32, z: f32) -> SharedShape {
    SharedShape::cuboid(x, y, z)
}

fn work() -> Work {
    Work::new()
}

/// A pair on its own, with what the backend would keep of it.
struct Bench {
    pair: Pair,
    manifolds: Vec<Manifold>,
    work: Work,
}

impl Bench {
    fn new(a: &SharedShape, b: &SharedShape) -> Bench {
        let shapes = Shapes::default();
        let forms = [a, b].map(|s| {
            shapes.add(s).unwrap();
            shapes.form(&*s.0).unwrap()
        });
        Bench {
            pair: Pair {
                forms,
                asked: None,
                patches: Vec::new(),
            },
            manifolds: Vec::new(),
            work: work(),
        }
    }

    fn at(&mut self, position: Vec3, rotation: Quat) {
        let pos12 = crate::convert::pose(position, rotation);
        let (manifolds, work) = (&mut self.manifolds, &mut self.work);
        self.pair.update(&pos12, 0.02, manifolds, work);
    }

    fn names(&self) -> Vec<([u32; 2], [FeatureId; 2])> {
        let points = self.pair.patches.iter().flat_map(|p| p.points());
        points.map(|p| (p.parts, p.point.feature)).collect()
    }

    fn places(&self) -> Vec<[Vec3; 2]> {
        let points = self.pair.patches.iter().flat_map(|p| p.points());
        points.map(|p| [p.point.on_a, p.point.on_b]).collect()
    }

    fn impulses(&self) -> Vec<f32> {
        let points = self.manifolds.iter().flat_map(|m| &m.points);
        points.map(|p| p.data.warmstart_impulse).collect()
    }

    /// Gives the points impulses of one each, as a solver that shares the weight evenly.
    fn load(&mut self) {
        for p in self.manifolds.iter_mut().flat_map(|m| &mut m.points) {
            p.data.warmstart_impulse = 1.0;
            p.data.impulse = 1.0;
        }
    }
}

/// A plate lies half over the edge of a table and rocks by a thousandth of a radian, round and round, once
/// in about 40 ticks. The names of the points at the rim change as it does, and their impulses are kept.
#[test]
fn impulses_stay_while_a_body_rocks_over_a_rim() {
    let mut rng = Rng::stream(1, StreamId(0));
    let ring = |y: f32| {
        (0..16).map(move |i| {
            let turn = i as f32 * std::f32::consts::TAU / 16.0;
            v3(vec3(0.6 * turn.sin(), y, 0.6 * turn.cos()))
        })
    };
    let round: Vec<Vector> = ring(-0.05).chain(ring(0.05)).collect();
    let round = SharedShape::convex_hull(&round).unwrap();
    let (corners, triangles) = box_triangles(vec3(1.0, 0.5, 1.0));
    let tables = [
        cuboid(1.0, 0.5, 1.0),
        SharedShape::trimesh(corners, triangles).unwrap(),
    ];
    let plates = [
        cuboid(0.5, 0.05, 0.4),
        round,
        SharedShape::cylinder(0.05, 0.6),
    ];
    let mut all_renamed = 0;
    for (t, table) in tables.iter().enumerate() {
        for (p, plate) in plates.iter().enumerate() {
            let mut bench = Bench::new(table, plate);
            let turn = Quat::from_axis_angle(Vec3::Y, 0.3);
            let (mut renamed, mut points, mut lost) = (0, 0, 0);
            let mut before: Vec<([Vec3; 2], _)> = Vec::new();
            for tick in 0..400 {
                let way = tick as f32 * 0.157;
                let lean = vec3(way.sin(), between(&mut rng, -0.1, 0.1), way.cos());
                let rock = Quat::from_axis_angle(lean.normalize_or_zero(), 1e-3);
                bench.at(vec3(0.9, 0.549, 0.13), rock * turn);
                let now: Vec<_> = bench.places().into_iter().zip(bench.names()).collect();
                assert!((2..=8).contains(&now.len()), "{t} {p} {now:?}");
                let near =
                    |p: &[Vec3; 2], q: &[Vec3; 2]| (0..2).any(|s| (p[s] - q[s]).length() < 0.009);
                for ((place, name), impulse) in now.iter().zip(bench.impulses()) {
                    // One point's impulses go to one point, so two in its place are not both given them.
                    let was_there = before.iter().any(|(was, _)| {
                        near(was, place) && now.iter().filter(|(p, _)| near(was, p)).count() == 1
                    });
                    let is_new = !before.iter().any(|(_, was)| was == name);
                    points += usize::from(was_there);
                    renamed += usize::from(was_there && is_new);
                    lost += usize::from(was_there && impulse == 0.0);
                }
                before = now;
                bench.load();
            }
            println!(
                "table {t}, plate {p}: {renamed} of {points} points renamed, {lost} impulses lost"
            );
            assert_eq!(lost, 0, "table {t}, plate {p}");
            all_renamed += renamed;
        }
    }
    assert!(all_renamed > 0, "no name changed, so nothing was shown");
}

fn box_triangles(h: Vec3) -> (Vec<Vector>, Vec<[u32; 3]>) {
    let corner = |i: u32| {
        let s = |bit: u32| if i & bit == 0 { -1.0 } else { 1.0 };
        v3(vec3(h.x * s(1), h.y * s(2), h.z * s(4)))
    };
    let quads = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let split = |[a, b, c, d]: [u32; 4]| [[a, b, c], [a, c, d]];
    (
        (0..8).map(corner).collect(),
        quads.into_iter().flat_map(split).collect(),
    )
}

/// Two equal boxes, corner on corner, where a corner is on the other's edge or not by the last bit: the
/// same four corners hold every tick, and nothing they carried is lost.
#[test]
fn equal_boxes_do_not_flicker() {
    let mut rng = Rng::stream(2, StreamId(0));
    let hull = |h: Vec3| SharedShape::convex_hull(&box_triangles(h).0).unwrap();
    let h = vec3(0.5, 0.25, 0.4);
    let boxes = [cuboid(h.x, h.y, h.z), hull(h)];
    for a in &boxes {
        for b in &boxes {
            let mut bench = Bench::new(a, b);
            for tick in 0..400 {
                let mut c = || between(&mut rng, -1e-8, 1e-8);
                let place = vec3(c(), 0.4999 + c(), c());
                let lean = vec3(c(), c(), c());
                bench.at(
                    place,
                    Quat {
                        x: lean.x,
                        y: lean.y,
                        z: lean.z,
                        w: 1.0,
                    },
                );
                assert_eq!(bench.names().len(), 4, "tick {tick}");
                let corners =
                    |p: &TrackedContact<ContactData>| p.local_p1.x.abs() * p.local_p1.z.abs();
                let points = bench.manifolds.iter().flat_map(|m| &m.points);
                let points: Vec<_> = points.map(corners).collect();
                assert!(
                    points.iter().all(|c| (c - 0.2).abs() < 1e-5),
                    "tick {tick}: {points:?}"
                );
                if tick > 0 {
                    assert_eq!(bench.impulses(), [1.0; 4], "tick {tick}");
                }
                bench.load();
            }
        }
    }
}

/// The contacts of a pair that has not moved are used again, not worked out again.
#[test]
fn a_pair_that_has_not_moved_is_not_asked_again() {
    let mut bench = Bench::new(&cuboid(1.0, 0.5, 1.0), &cuboid(0.3, 0.3, 0.3));
    let (place, turn) = (vec3(0.1, 0.79, 0.2), Quat::from_axis_angle(Vec3::Y, 0.4));
    bench.at(place, turn);
    bench.load();
    let held = bench.manifolds[0].points.clone();
    assert_eq!(held.len(), 4);
    // The kernel would find these again.
    bench.pair.patches.clear();
    bench.at(place, turn);
    assert!(bench.pair.patches.is_empty());
    assert_eq!(bench.impulses(), [1.0; 4]);
    bench.at(place + vec3(1e-4, 0.0, 0.0), turn);
    assert_eq!(bench.pair.patches.len(), 1);
}

fn hull_of(form: &Form) -> &Arc<Hull> {
    match form {
        Form::Piece(Piece::Hull(hull)) => hull,
        _ => panic!("not a hull"),
    }
}

/// One kernel shape for each content, however many backend shapes have it, and none once they are gone.
#[test]
fn forms_are_shared_by_content() {
    let shapes = Shapes::default();
    let points = |x: f32| box_triangles(vec3(x, 0.2, 0.3)).0;
    let hull = |x: f32| SharedShape::convex_hull(&points(x)).unwrap();
    let (one, same, other) = (hull(0.1), hull(0.1), hull(0.11));
    for s in [&one, &same, &other] {
        shapes.add(s).unwrap();
    }
    let [a, b, c] = [&one, &same, &other].map(|s| shapes.get(&*s.0).unwrap());
    assert!(Arc::ptr_eq(hull_of(&a), hull_of(&b)));
    assert!(!Arc::ptr_eq(hull_of(&a), hull_of(&c)));
    // A compound of the same hull has the same one.
    let place = |x: f32| crate::convert::pose(vec3(x, 0.0, 0.0), Quat::IDENTITY);
    let pair = SharedShape::compound(vec![(place(-1.0), one.clone()), (place(1.0), same.clone())]);
    shapes.add(&pair).unwrap();
    assert!(matches!(shapes.get(&*pair.0), Some(Form::Compound(_))));
    assert_eq!(shapes.0.read().unwrap().by_content.len(), 3);
    drop((one, same, other, pair, a, b, c));
    for i in 0..80 {
        shapes.add(&hull(0.2 + 0.001 * i as f32)).unwrap();
    }
    let registry = shapes.0.read().unwrap();
    assert!(registry.known.len() <= 65 && registry.by_content.len() <= 65);
}

/// A hull the kernel can't be sure of is refused when it is registered, not at its first contact.
#[test]
fn a_hull_that_is_not_closed_is_refused() {
    let shapes = Shapes::default();
    let shape = SharedShape::convex_hull(&box_triangles(vec3(0.1, 0.2, 0.3)).0).unwrap();
    let error = shapes.add_hull(&shape, &[[0, 1, 2], [0, 2, 3], [1, 2, 3], [0, 1, 3]]);
    let error = error.unwrap_err().to_string();
    assert!(
        error.contains("the contact kernel refused a hull"),
        "{error}"
    );
    assert!(shapes.get(&*shape.0).is_none());
}

#[test]
fn hash_words_is_the_hash_of_the_bytes() {
    let block = HASH_BLOCK / 4;
    for count in [0, 1, block - 1, block, block + 1, 10_000] {
        let words = (0..count as u32).map(|i| i.wrapping_mul(0x9e37_79b9));
        let bytes: Vec<u8> = words.clone().flat_map(u32::to_le_bytes).collect();
        let mut hasher = blake3::Hasher::new();
        hash_words(&mut hasher, words);
        assert_eq!(hasher.finalize(), blake3::hash(&bytes), "{count} words");
    }
}
