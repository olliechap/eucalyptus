//! PHYS-85: a height field given as values is the ground that a batch read from its bytes is, with
//! handles of its own.

use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::faults::contact_forms_made;
use euc_physics::*;
use euc_physics_format::{encode, CookedShape, HeightField};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Bumps of a metre over 48 by 32 m, with holes, and a material for each cell.
fn ground() -> HeightFieldBatch {
    let (rows, cols) = (25u32, 37u32);
    let cells = (rows - 1) * (cols - 1);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        ((seed >> 33) % below) as u16
    };
    let mut holes = vec![0u32; cells.div_ceil(32) as usize];
    for _ in 0..40 {
        let cell = usize::from(random(u64::from(cells)));
        holes[cell / 32] |= 1 << (cell % 32);
    }
    HeightFieldBatch {
        field: HeightField {
            rows,
            cols,
            scale: [48.0, 1.0, 32.0],
            height_min: -0.5,
            height_step: 0.01,
            heights: (0..rows * cols).map(|_| random(100)).collect(),
            holes: Some(holes),
            materials: Some((0..cells).map(|_| random(8)).collect()),
        },
        origin: wp(3.0, 2.0, -5.0),
        layer: CollisionLayer::new(3).unwrap(),
        material: PhysicsMaterialId(6),
        user_tag: 77,
    }
}

fn direct(
    batch: &HeightFieldBatch,
    grid: Option<&RegionGrid>,
    world_origin: WorldPos,
) -> Result<PreparedStaticBatch, String> {
    let batch = PreparedStaticBatch::prepare_height_field(batch.clone(), grid, world_origin);
    batch.map_err(|e| e.to_string())
}

/// The same through the two file forms.
fn from_bytes(
    batch: &HeightFieldBatch,
    grid: Option<&RegionGrid>,
    world_origin: WorldPos,
) -> Result<PreparedStaticBatch, String> {
    let shape = CookedShape::HeightField(batch.field.clone());
    let at = batch.origin.0;
    let data = StaticBatchData {
        origin: [at.x, at.y, at.z],
        shapes: vec![encode(&shape, [0; 16]).map_err(|e| e.to_string())?],
        parts: vec![StaticBatchPart {
            shape: PartShape::Cooked(0),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            material: batch.material.0,
            layer: batch.layer.index(),
            user_tag: batch.user_tag,
        }],
    };
    let batch = match grid {
        Some(_) => PreparedStaticBatch::prepare(&data, grid),
        None => PreparedStaticBatch::prepare_at(&data, world_origin),
    };
    batch.map_err(|e| e.to_string())
}

type Change = fn(&mut HeightFieldBatch);

type Prepare =
    fn(&HeightFieldBatch, Option<&RegionGrid>, WorldPos) -> Result<PreparedStaticBatch, String>;

#[test]
fn a_field_given_as_values_is_the_ground_of_its_bytes() {
    let jobs = JobSystem::new(0);
    // With no grid, off the origin, and where four regions meet under it.
    let grid = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    for (regions, origin) in [
        (None, WorldPos::ORIGIN),
        (None, wp(2_000.0, 0.0, 0.0)),
        (Some(grid), WorldPos::ORIGIN),
    ] {
        let mut ground = ground();
        ground.origin.0.x += origin.0.x;
        let middle = ground.origin.0;
        let run = |prepare: Prepare| {
            let mut w = PhysicsWorld::new(PhysicsWorldDesc {
                deterministic: true,
                regions,
                origin,
                in_house_detection: true,
                ..PhysicsWorldDesc::default()
            })
            .unwrap();
            let batch = prepare(&ground, regions.as_ref(), origin).unwrap();
            let bounds = batch.bounds();
            w.insert_static_batch(&batch).unwrap();
            let mut hits = Vec::new();
            for i in 0..2_000u32 {
                let (x, z) = (f64::from(i % 50) - 24.7, f64::from(i / 50) * 0.8 - 15.9);
                let from = wp(middle.x + x, middle.y + 5.0, middle.z + z);
                let ray = Ray::new(from, Vec3::new(0.05, -1.0, 0.03).normalize_or_zero(), 20.0);
                let hit = w.query().raycast(&ray, &QueryFilter::default());
                hits.push(hit.map(|h| {
                    assert_eq!(h.body, batch.body());
                    let at = h.position.0;
                    let at = [at.x, at.y, at.z].map(f64::to_bits);
                    let normal = [h.normal.x, h.normal.y, h.normal.z].map(f32::to_bits);
                    let what = (h.material, h.feature, h.user_tag, h.part);
                    (at, normal, h.distance.to_bits(), what)
                }));
            }
            let mut bodies = Vec::new();
            for i in 0..30u32 {
                let (x, z) = (f64::from(i % 6) * 6.0 - 15.0, f64::from(i / 6) * 5.0 - 10.0);
                let body = BodyDesc::dynamic(wp(middle.x + x, middle.y + 1.5, middle.z + z));
                let body = w.create_body(&body).unwrap();
                let shape = match i % 3 {
                    0 => ShapeRef::sphere(0.3),
                    1 => ShapeRef::cuboid(Vec3::new(0.3, 0.2, 0.4)),
                    _ => ShapeRef::capsule(0.3, 0.2),
                };
                w.attach_collider(body, &ColliderDesc::new(shape)).unwrap();
                bodies.push(body);
            }
            let mut poses = Vec::new();
            for _ in 0..180 {
                w.step(&jobs, 1.0 / 60.0);
                poses.extend(bodies.iter().map(|b| {
                    let (at, turn) = w.body_pose(*b).unwrap();
                    let turn = [turn.x, turn.y, turn.z, turn.w].map(f32::to_bits);
                    ([at.0.x, at.0.y, at.0.z].map(f64::to_bits), turn)
                }));
            }
            let ended = bodies.iter().map(|b| w.body_pose(*b).unwrap().0 .0.y);
            let on_it = ended.filter(|y| (*y - middle.y).abs() < 1.5).count();
            assert!(on_it > 15, "{on_it} bodies lie on the ground");
            (bounds, hits, poses)
        };
        let (values, bytes) = (run(direct), run(from_bytes));
        assert_eq!(values.0, bytes.0, "bounds");
        assert_eq!(values.1, bytes.1, "rays");
        assert!(values.2 == bytes.2, "a body moved otherwise");
        let materials = values.1.iter().flatten().map(|h| h.3 .0);
        let materials = materials.collect::<std::collections::BTreeSet<_>>();
        assert_eq!(materials.len(), 8, "every cell material is met");
        let missed = values.1.iter().filter(|h| h.is_none()).count();
        assert!(missed > 20, "rays go through the holes: {missed}");
    }
}

#[test]
fn a_bad_field_is_refused_as_its_bytes_are() {
    let bad: [(&str, Change); 15] = [
        ("one row", |b| b.field.rows = 1),
        ("too many columns", |b| b.field.cols = 5_000),
        ("too few heights", |b| {
            b.field.heights.pop();
        }),
        ("a scale that is no number", |b| b.field.scale[0] = f32::NAN),
        ("an endless lowest height", |b| {
            b.field.height_min = f32::INFINITY;
        }),
        ("a negative step", |b| b.field.height_step = -0.01),
        ("bounds past what a number holds", |b| {
            b.field.height_step = f32::MAX;
        }),
        ("no height at all to steps past what a number holds", |b| {
            (b.field.scale[1], b.field.height_step) = (0.0, f32::MAX);
        }),
        ("too few holes", |b| {
            b.field.holes.as_mut().unwrap().pop();
        }),
        ("a hole past the last cell", |b| {
            // 23 by 36 cells leave bits of the last word over.
            b.field.rows -= 1;
            b.field.heights.truncate(24 * 37);
            b.field.materials = None;
            let holes = b.field.holes.as_mut().unwrap();
            holes.truncate((23usize * 36).div_ceil(32));
            *holes.last_mut().unwrap() = 1 << 31;
        }),
        ("too few materials", |b| {
            b.field.materials.as_mut().unwrap().pop();
        }),
        ("a triangle over the cap", |b| b.field.scale[0] = 60_000.0),
        ("a cell over the cap by its height", |b| {
            b.field.height_step = 20.0;
        }),
        ("an origin that is no number", |b| b.origin.0.y = f64::NAN),
        ("nowhere near its region", |b| b.field.scale[2] = 900.0),
    ];
    let grid = RegionGrid::new(WorldPos::ORIGIN, 256.0).unwrap();
    for (what, spoil) in bad {
        let mut batch = ground();
        spoil(&mut batch);
        let values = direct(&batch, Some(&grid), WorldPos::ORIGIN).expect_err(what);
        let bytes = from_bytes(&batch, Some(&grid), WorldPos::ORIGIN).expect_err(what);
        assert!(values.ends_with(&bytes), "{what}: {values:?}, {bytes:?}");
    }
    let nowhere = wp(f64::INFINITY, 0.0, 0.0);
    let values = direct(&ground(), None, nowhere).unwrap_err();
    assert_eq!(values, from_bytes(&ground(), None, nowhere).unwrap_err());
}

#[test]
fn handles_come_from_the_content_and_nothing_else() {
    let handles = |batch: &HeightFieldBatch, origin: WorldPos| {
        let batch = direct(batch, None, origin).unwrap();
        (batch.body(), batch.part_collider(0))
    };
    let whole = handles(&ground(), WorldPos::ORIGIN);
    assert_eq!(handles(&ground(), wp(500.0, 0.0, 0.0)), whole);
    let bytes = from_bytes(&ground(), None, WorldPos::ORIGIN).unwrap();
    assert_ne!(bytes.body(), whole.0);

    // On one thread, and on four at once.
    for threads in [1, 4] {
        let made: Vec<_> = std::thread::scope(|s| {
            let each = (0..threads).map(|_| s.spawn(|| handles(&ground(), WorldPos::ORIGIN)));
            let each: Vec<_> = each.collect();
            each.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(made.iter().all(|h| *h == whole), "{threads} threads");
    }

    let changes: [Change; 12] = [
        |b| b.field.scale[0] = 49.0,
        |b| b.field.height_min = -0.4,
        |b| b.field.height_step = 0.02,
        |b| *b.field.heights.last_mut().unwrap() ^= 1,
        |b| b.field.holes.as_mut().unwrap()[0] ^= 1,
        |b| b.field.holes = None,
        |b| *b.field.materials.as_mut().unwrap().last_mut().unwrap() ^= 1,
        |b| b.field.materials = None,
        |b| b.origin.0.z += 1.0,
        |b| b.layer = CollisionLayer::new(4).unwrap(),
        |b| b.material.0 += 1,
        |b| b.user_tag += 1,
    ];
    let mut all = vec![whole.0];
    for change in changes {
        let mut batch = ground();
        change(&mut batch);
        all.push(handles(&batch, WorldPos::ORIGIN).0);
    }
    all.sort();
    all.dedup();
    assert_eq!(all.len(), changes.len() + 1, "two contents have one handle");

    // One content in two spellings: a negative zero, and a mask without a hole.
    let mut plain = ground();
    (plain.field.height_min, plain.origin.0.x) = (0.0, 0.0);
    plain.field.holes = None;
    let mut other = plain.clone();
    (other.field.height_min, other.origin.0.x) = (-0.0, -0.0);
    other.field.holes = Some(vec![0; (24usize * 36).div_ceil(32)]);
    let one = handles(&plain, WorldPos::ORIGIN);
    assert_eq!(handles(&other, WorldPos::ORIGIN), one);
}

#[test]
fn a_field_makes_its_contact_form_once_and_off_the_tick() {
    let before = contact_forms_made();
    let batch = direct(&ground(), None, WorldPos::ORIGIN).unwrap();
    assert_eq!(contact_forms_made() - before, 1);
    let mut w = PhysicsWorld::new(PhysicsWorldDesc {
        in_house_detection: true,
        ..PhysicsWorldDesc::default()
    })
    .unwrap();
    w.insert_static_batch(&batch).unwrap();
    assert_eq!(contact_forms_made() - before, 1);
    assert!(batch.memory_bytes() > 25 * 37 * 2 * size_of::<f32>());

    // One that the kernel refuses is refused by the insert, with the words of a batch from bytes.
    let mut under = ground();
    under.field.scale[1] = -1.0;
    let mut refused = |prepare: Prepare| {
        let batch = prepare(&under, None, WorldPos::ORIGIN).unwrap();
        w.insert_static_batch(&batch).unwrap_err().to_string()
    };
    let words = refused(direct);
    assert!(words.contains("the contact kernel refused"), "{words}");
    assert_eq!(words, refused(from_bytes));
}
