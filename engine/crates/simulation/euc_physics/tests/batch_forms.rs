//! PHYS-84: a static batch brings the contact kernel's forms of its shapes, so putting it into a
//! world makes none on the thread that steps the world.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::faults::{
    contact_forms_known, contact_forms_made, set_batch_forms_off, set_forms_kept,
};
use euc_physics::*;
use euc_physics_format::{encode, ConvexHull, CookedShape, HeightField, TriMesh};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn cooked(shape: CookedShape) -> Vec<u8> {
    encode(&shape, [0; 16]).unwrap()
}

/// A tetrahedron `size` metres along each axis.
fn hull(size: f32) -> ConvexHull {
    ConvexHull {
        vertices: vec![
            [0.0, 0.0, 0.0],
            [size, 0.0, 0.0],
            [0.0, size, 0.0],
            [0.0, 0.0, size],
        ],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    }
}

fn field(seed: u16, height: f32) -> HeightField {
    let n = 17;
    HeightField {
        rows: n,
        cols: n,
        scale: [32.0, height, 32.0],
        height_min: 0.0,
        height_step: 0.01,
        heights: (0..n * n).map(|i| (i % 23) as u16 + seed).collect(),
        holes: None,
        materials: None,
    }
}

fn part(shape: PartShape, translation: [f32; 3]) -> StaticBatchPart {
    StaticBatchPart {
        shape,
        translation,
        rotation: [0.0, 0.0, 0.0, 1.0],
        material: 0,
        layer: 0,
        user_tag: 0,
    }
}

/// A batch at the origin with a height field, a mesh, a cooked compound, hulls and primitives,
/// 130 parts of its compound among them, so that it is cut in three pieces.
fn everything() -> StaticBatchData {
    let second = {
        let mut h = hull(0.8);
        h.vertices.iter_mut().for_each(|v| v[0] += 1.0);
        h
    };
    let mesh = TriMesh {
        vertices: vec![
            [-6.0, 0.0, -6.0],
            [6.0, 0.0, -6.0],
            [6.0, 1.0, 6.0],
            [-6.0, 1.0, 6.0],
        ],
        triangles: vec![[0, 2, 1], [0, 3, 2]],
        materials: None,
    };
    let mut parts = vec![
        part(PartShape::Cooked(0), [0.0; 3]),
        part(PartShape::Cooked(1), [0.0, 1.0, 0.0]),
        part(PartShape::Cooked(2), [4.0, 1.5, 4.0]),
    ];
    parts.extend((0..130u32).map(|i| {
        let at = [
            (i % 12) as f32 * 1.5 - 8.0,
            0.5,
            (i / 12) as f32 * 1.5 - 8.0,
        ];
        match i % 3 {
            0 => part(PartShape::Cooked(3), at),
            1 => part(PartShape::Cuboid([0.3, 0.4, 0.3]), at),
            _ => part(PartShape::Ball(0.3), at),
        }
    }));
    StaticBatchData {
        origin: [0.0; 3],
        shapes: vec![
            cooked(CookedShape::HeightField(field(0, 1.0))),
            cooked(CookedShape::TriMesh(mesh)),
            cooked(CookedShape::Compound(vec![hull(1.0), second])),
            cooked(CookedShape::Convex(hull(0.7))),
        ],
        parts,
    }
}

/// How the batch goes in: a world with no grid, one whose four regions meet at the batch's
/// origin, and one with no grid that takes the batch in as pieces.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Whole,
    FourRegions,
    Destructible,
}

const WAYS: [Way; 3] = [Way::Whole, Way::FourRegions, Way::Destructible];

fn grid(way: Way) -> Option<RegionGrid> {
    (way == Way::FourRegions).then(|| RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap())
}

fn world(way: Way) -> PhysicsWorld {
    PhysicsWorld::new(PhysicsWorldDesc {
        deterministic: true,
        regions: grid(way),
        in_house_detection: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap()
}

fn prepare(way: Way) -> PreparedStaticBatch {
    let batch = PreparedStaticBatch::prepare(&everything(), grid(way).as_ref()).unwrap();
    if way == Way::Destructible {
        batch.destructible()
    } else {
        batch
    }
}

/// How many forms `f` makes.
fn forms<T>(f: impl FnOnce() -> T) -> (u64, T) {
    let before = contact_forms_made();
    let out = f();
    (contact_forms_made() - before, out)
}

/// Runs `f` with batches that bring no forms.
fn without_forms<T>(f: impl FnOnce() -> T) -> T {
    let was = set_batch_forms_off(true);
    let out = f();
    set_batch_forms_off(was);
    out
}

#[test]
fn an_insert_makes_no_contact_form() {
    for way in WAYS {
        let mut w = world(way);
        let (made, batch) = forms(|| prepare(way));
        // The field, the mesh, three hulls and the compound of the rest, and its pieces.
        let pieces = if way == Way::Destructible { 3 } else { 0 };
        assert_eq!(made, 6 + pieces, "{way:?}");
        let (made, id) = forms(|| w.insert_static_batch(&batch).unwrap());
        assert_eq!(made, 0, "{way:?}");
        w.remove_static_batch(id).unwrap();
        // Without them the insert has it all to do.
        let (made, _) = without_forms(|| {
            let batch = prepare(way);
            let mut w = world(way);
            forms(|| w.insert_static_batch(&batch).unwrap())
        });
        assert!(made >= 6, "{way:?}: {made}");
    }
}

#[test]
fn the_first_part_out_makes_one_form() {
    // Cut after it went in, and by hand rather than marked: the world is told of the pieces then.
    let mut w = world(Way::Whole);
    let batch = prepare(Way::Whole);
    w.insert_static_batch(&batch).unwrap();
    let (made, ()) = forms(|| batch.prepare_part_removal());
    assert_eq!(made, 3);
    let post = batch.part_collider(4);
    let (made, _) = forms(|| w.replace_static_with_compound(post, &[]).unwrap());
    // What is left of the piece it was in.
    assert_eq!(made, 1);
}

#[test]
fn forms_from_prepare_change_no_contact() {
    let jobs = JobSystem::new(0);
    let run = |way: Way| {
        let mut w = world(way);
        w.insert_static_batch(&prepare(way)).unwrap();
        for i in 0..30u32 {
            let (x, z) = ((i % 6) as f64 * 2.3 - 6.0, (i / 6) as f64 * 2.3 - 5.0);
            let body = BodyDesc::dynamic(wp(x, 4.0 + f64::from(i % 4) * 0.4, z));
            let body = w.create_body(&body).unwrap();
            let shape = match i % 3 {
                0 => ShapeRef::sphere(0.3),
                1 => ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.4)),
                _ => ShapeRef::capsule(0.3, 0.2),
            };
            w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
        }
        let hashes: Vec<_> = (0..240)
            .map(|_| {
                w.step(&jobs, 1.0 / 60.0);
                w.state_hash()
            })
            .collect();
        let touching = (w.bodies().into_iter()).filter(|b| w.body_pose(*b).unwrap().0 .0.y < 3.0);
        assert!(touching.count() > 20, "{way:?}: too few have landed");
        hashes
    };
    for way in WAYS {
        assert_eq!(run(way), without_forms(|| run(way)), "{way:?}");
    }
}

#[test]
fn a_shape_the_kernel_refuses_is_refused_by_the_insert() {
    // Upside down: the format and the backend take it.
    let data = StaticBatchData {
        origin: [0.0; 3],
        shapes: vec![cooked(CookedShape::HeightField(field(0, -1.0)))],
        parts: vec![part(PartShape::Cooked(0), [0.0; 3])],
    };
    let refused = || {
        let batch = PreparedStaticBatch::prepare(&data, None).unwrap();
        let mut w = world(Way::Whole);
        let before = w.state_hash();
        let err = w.insert_static_batch(&batch).unwrap_err().to_string();
        assert_eq!((w.state_hash(), w.static_batches()), (before, 0));
        err
    };
    let err = refused();
    assert!(err.contains("the contact kernel refused"), "{err}");
    assert_eq!(err, without_forms(refused));
}

#[test]
fn shapes_of_batches_that_left_are_forgotten() {
    let jobs = JobSystem::new(0);
    let one = |seed: u16, x: f64| {
        let data = StaticBatchData {
            origin: [x, 0.0, 0.0],
            shapes: vec![cooked(CookedShape::HeightField(field(seed, 1.0)))],
            parts: vec![part(PartShape::Cooked(0), [0.0; 3])],
        };
        PreparedStaticBatch::prepare(&data, None).unwrap()
    };
    let churn = |count: u16| {
        let mut w = world(Way::Whole);
        w.insert_static_batch(&one(0, 0.0)).unwrap();
        let ball = w
            .create_body(&BodyDesc::dynamic(wp(0.0, 1.0, 0.0)))
            .unwrap();
        w.attach_collider(ball, &ColliderDesc::new(ShapeRef::sphere(0.25)))
            .unwrap();
        let snapshot = w.snapshot();
        let steps = |w: &mut PhysicsWorld| {
            (0..60).for_each(|_| {
                w.step(&jobs, 1.0 / 60.0);
            });
            w.state_hash()
        };
        let first = steps(&mut w);
        let mut most = (0, 0);
        for i in 1..=count {
            let id = w.insert_static_batch(&one(i, 100.0)).unwrap();
            let (known, forms) = contact_forms_known(&w);
            most = (most.0.max(known), most.1.max(forms));
            w.remove_static_batch(id).unwrap();
        }
        // The one that stayed still has its form: the ball lies on it as it did.
        w.restore(&snapshot).unwrap();
        assert_eq!(steps(&mut w), first);
        most
    };
    let (known, forms) = churn(1_000);
    assert!(known <= 65 && forms <= 65, "{known} known, {forms} forms");
    let was = set_forms_kept(true);
    let kept = churn(200);
    set_forms_kept(was);
    assert!(kept.0 > 65 && kept.1 > 65, "{kept:?}");
}
