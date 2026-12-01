//! Compact static instances and origin moves (REND-10): the numbers behind the precision gate.
//! Positions are checked against `f64`, 100 km from the world origin; uploads are counted in
//! bytes; and a move of the origin is checked instance by instance and in the picture. GPU
//! tests return early when there is no adapter.

use euc_math::{CellFrame, DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, GpuScene, InstanceDesc, InstanceId, Mat4Ext, MaterialParams, MeshData,
    Renderer, RendererDesc, RendererSettings, StaticCellId, StaticInstance, View, ViewId,
    FLAG_CAST_SHADOW, FLAG_HIDDEN, FULL_INSTANCE_BYTES, STATIC_CELL_STRIDE, STATIC_INSTANCE_BYTES,
};
use euc_rhi::Device;

/// The corner of the test world: 100 km out on X and Z.
const FAR: f64 = 100_000.0;
const CELL_M: f64 = 128.0;
/// Bytes of an instance in the full layout on the GPU: its slot's record, and two transforms,
/// bounds and overrides (REND-34).
const FULL_BYTES: u64 = STATIC_INSTANCE_BYTES + FULL_INSTANCE_BYTES;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A xorshift stream of values in 0..1.
fn stream(seed: u64) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn rotation(next: &mut impl FnMut() -> f64) -> Quat {
    let q = [next() - 0.5, next() - 0.5, next() - 0.5, next() - 0.5];
    let len = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.0e-9);
    let [x, y, z, w] = q.map(|v| (v / len) as f32);
    Quat { x, y, z, w }
}

fn scene(max: u32) -> Option<(Device, GpuScene, GeometryId)> {
    let device = Device::headless_for_test()?;
    let mut scene = GpuScene::new(&device, max).ok()?;
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    Some((device, scene, geometry))
}

/// The cell whose minimum corner is `(cx, cz)` cells from the far corner, with its reference
/// height at 40 m.
fn cell(scene: &mut GpuScene, cx: i32, cz: i32) -> (StaticCellId, CellFrame) {
    let frame = CellFrame::new(
        at(
            FAR + f64::from(cx) * CELL_M,
            40.0,
            FAR + f64::from(cz) * CELL_M,
        ),
        CELL_M,
    )
    .unwrap();
    (scene.add_static_cell(frame).unwrap(), frame)
}

/// A random instance inside `frame`, within 60 m of its reference height.
fn random_desc(
    next: &mut impl FnMut() -> f64,
    frame: &CellFrame,
    geometry: GeometryId,
) -> InstanceDesc {
    let o = frame.origin().0;
    let s = 0.25 + next() as f32 * 4.0;
    InstanceDesc {
        position: at(
            o.x + next() * (CELL_M - 0.001),
            o.y + (next() - 0.5) * 120.0,
            o.z + next() * (CELL_M - 0.001),
        ),
        rotation: rotation(next),
        scale: Vec3::new(s, s, s),
        ..InstanceDesc::new(geometry, frame.origin())
    }
}

/// The GPU's columns for every slot.
struct Columns {
    transforms: Vec<f32>,
    previous: Vec<f32>,
    bounds: Vec<f32>,
    info: Vec<u32>,
}

impl Columns {
    /// What the scene's accessors give every slot: what every shader reads (REND-32).
    fn read(device: &Device, scene: &mut GpuScene) -> Self {
        let slots = scene.read_instances(device).expect("readback");
        Self {
            transforms: slots.iter().flat_map(|s| s.transform).collect(),
            previous: slots.iter().flat_map(|s| s.previous).collect(),
            bounds: slots.iter().flat_map(|s| s.sphere).collect(),
            info: slots.iter().flat_map(|s| s.info).collect(),
        }
    }

    fn rows(&self, slot: u32) -> &[f32] {
        &self.transforms[slot as usize * 12..][..12]
    }

    /// Where the GPU puts the instance in `slot`, in world coordinates.
    fn world(&self, slot: u32, origin: WorldPos) -> DVec3 {
        let r = self.rows(slot);
        DVec3::new(
            origin.0.x + f64::from(r[3]),
            origin.0.y + f64::from(r[7]),
            origin.0.z + f64::from(r[11]),
        )
    }
}

fn distance(a: DVec3, b: DVec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// Checks every instance's GPU columns against what the scene says on the CPU: the transform
/// and bounds within `tolerance_m` (and a like part of the scale), the info exactly, and the
/// previous transform equal to the current one for everything at rest.
fn assert_matches_cpu(device: &Device, scene: &mut GpuScene, tolerance_m: f32, what: &str) {
    let columns = Columns::read(device, scene);
    for slot in 0..scene.len() {
        let id = scene.slot_instance(slot).unwrap();
        let cpu = scene.transform(id).unwrap().to_affine_rows();
        let gpu = columns.rows(slot);
        let scale = cpu[0].hypot(cpu[1]).hypot(cpu[2]).max(1.0);
        for (i, (c, g)) in cpu.iter().zip(gpu).enumerate() {
            let bound = if i % 4 == 3 {
                tolerance_m
            } else {
                scale * 1.0e-5
            };
            assert!(
                (c - g).abs() <= bound,
                "{what}: slot {slot} row value {i}: cpu {c}, gpu {g}"
            );
        }
        assert_eq!(
            gpu,
            &columns.previous[slot as usize * 12..][..12],
            "{what}: slot {slot} is at rest"
        );
        let (centre, radius) = scene.bounds(id).unwrap();
        let b = &columns.bounds[slot as usize * 4..][..4];
        for (c, g) in [centre.x, centre.y, centre.z].iter().zip(b) {
            assert!(
                (c - g).abs() <= tolerance_m + scale * 1.0e-5,
                "{what}: bounds"
            );
        }
        assert!((radius - b[3]).abs() <= radius * 1.0e-5, "{what}: radius");
        let info = &columns.info[slot as usize * 4..][..4];
        let (_, geometry, flags) = scene.draw_items().nth(slot as usize).unwrap();
        assert_eq!(info[0], geometry.0, "{what}: geometry");
        assert_eq!(info[1], scene.slot_material(slot).unwrap().0, "{what}");
        assert_eq!(info[2], flags, "{what}: flags");
        assert_eq!(info[3], u32::MAX, "{what}: no skin");
    }
}

/// The gate: 100 km from the world origin, a compact instance is where its `f64` position
/// says, to well under a tenth of a millimetre, and it is where the full layout puts it.
#[test]
fn compact_instances_are_exact_100_km_from_the_world_origin() {
    let Some((device, mut scene, geometry)) = scene(8192) else {
        return;
    };
    scene.rebase(at(FAR + 190.0, 55.0, FAR + 170.0));
    let mut next = stream(0x2545_f491_4f6c_dd1d);
    let mut spawned = Vec::new();
    for (cx, cz) in [(0, 0), (1, 0), (2, 1), (-1, 2), (3, 3)] {
        let (id, frame) = cell(&mut scene, cx, cz);
        for _ in 0..400 {
            let desc = random_desc(&mut next, &frame, geometry);
            let compact = scene.spawn_static(id, desc).unwrap();
            let full = scene.spawn(desc).unwrap();
            assert_eq!(scene.is_compact(compact), Some(true));
            assert_eq!(scene.is_compact(full), Some(false));
            spawned.push((desc, compact, full));
        }
    }
    scene.upload(&device).unwrap();
    assert_eq!(scene.compact_len(), 2000);
    let columns = Columns::read(&device, &mut scene);
    let origin = scene.origin();
    let (mut worst, mut worst_vs_full, mut worst_rotation) = (0.0f64, 0.0f64, 0.0f32);
    for (desc, compact, full) in &spawned {
        let (c, f) = (scene.slot(*compact).unwrap(), scene.slot(*full).unwrap());
        worst = worst.max(distance(columns.world(c, origin), desc.position.0));
        worst_vs_full =
            worst_vs_full.max(distance(columns.world(c, origin), columns.world(f, origin)));
        for (i, (a, b)) in columns.rows(c).iter().zip(columns.rows(f)).enumerate() {
            if i % 4 != 3 {
                worst_rotation = worst_rotation.max((a - b).abs() / desc.scale.x);
            }
        }
    }
    // An f32 measured from the world origin has 7.8 mm steps out here.
    let world_f32_step = f64::from(f32::EPSILON) * 65_536.0;
    println!(
        "100 km out, within 700 m of the scene origin: worst error against f64 {:.1} µm, \
         against the full layout {:.1} µm, rotation matrix {:.2e}; an f32 world position \
         would step by {:.1} mm",
        worst * 1.0e6,
        worst_vs_full * 1.0e6,
        worst_rotation,
        world_f32_step * 1.0e3
    );
    assert!(worst < 1.0e-4, "{worst} m from the f64 position");
    assert!(
        worst_vs_full < 1.0e-4,
        "{worst_vs_full} m from the full layout"
    );
    // 0.008 degrees of rotation.
    assert!(worst_rotation < 3.0e-4, "{worst_rotation}");
    assert_matches_cpu(&device, &mut scene, 1.0e-4, "after the first upload");
}

/// 32 bytes go to the GPU for a static instance, where the full layout sends 176; on the CPU a
/// slot is at most 40 bytes.
#[test]
fn a_static_instance_uploads_32_bytes() {
    let Some((device, mut scene, geometry)) = scene(8192) else {
        return;
    };
    assert_eq!(STATIC_INSTANCE_BYTES, 32);
    assert_eq!(std::mem::size_of::<StaticInstance>(), 32);
    scene.upload(&device).unwrap();
    let mut next = stream(7);
    let (id, frame) = cell(&mut scene, 0, 0);
    for _ in 0..1000 {
        scene
            .spawn_static(id, random_desc(&mut next, &frame, geometry))
            .unwrap();
    }
    let stats = scene.upload(&device).unwrap();
    assert_eq!(
        stats.uploaded_bytes,
        1000 * STATIC_INSTANCE_BYTES + STATIC_CELL_STRIDE
    );
    assert_eq!(stats.compact_instances, 1000);
    assert_eq!(stats.static_cells, 1);

    // Instances in the full layout (few enough that the buffers do not grow).
    for _ in 0..20 {
        scene
            .spawn(random_desc(&mut next, &frame, geometry))
            .unwrap();
    }
    let stats = scene.upload(&device).unwrap();
    assert_eq!(stats.uploaded_bytes, 20 * FULL_BYTES);
    println!(
        "per instance: {} bytes compact, {FULL_BYTES} full",
        STATIC_INSTANCE_BYTES
    );
    // Nothing changed: nothing is sent.
    assert_eq!(scene.upload(&device).unwrap().uploaded_bytes, 0);
}

/// What the GPU holds per instance (REND-34): a static instance is its 32-byte record and
/// nothing else; a full instance its record and 144 bytes of data. Before REND-34 the GPU held a
/// static instance's record and 160 expanded bytes (192 in all), and 160 for a full one.
#[test]
fn a_static_instance_holds_32_bytes_on_the_gpu() {
    let Some((device, mut scene, geometry)) = scene(1 << 16) else {
        return;
    };
    let mut next = stream(21);
    for c in 0..8 {
        let (id, frame) = cell(&mut scene, c, 0);
        for _ in 0..4000 {
            scene
                .spawn_static(id, random_desc(&mut next, &frame, geometry))
                .unwrap();
        }
    }
    for _ in 0..100 {
        let desc = InstanceDesc::new(geometry, at(FAR + 5.0, 40.0, FAR + 5.0));
        scene.spawn(desc).unwrap();
    }
    scene.upload(&device).unwrap();
    let tables = scene.table_bytes();
    let data = device.buffer_desc(scene.instance_data()).unwrap().size;
    assert_eq!(data, tables.total());
    let slots = u64::from(scene.capacity());
    assert_eq!(tables.records, slots * STATIC_INSTANCE_BYTES);
    let full_slots = tables.full / FULL_INSTANCE_BYTES;
    assert!((100..=256).contains(&full_slots), "{full_slots}");
    let resident = tables.records + tables.full + tables.cells;
    let per_static = (tables.records + tables.cells) as f64 / 32_000.0;
    println!(
        "GPU bytes: {STATIC_INSTANCE_BYTES} a static instance (192 before REND-34), {FULL_BYTES} a \
         full one (160 before); 32,000 static and 100 full instances hold {resident} bytes \
         ({per_static:.1} a static instance with buffer headroom and the cell table)"
    );
    assert!(per_static < 40.0, "{per_static}");
}

/// A move of the origin costs one table entry per cell and the full instances, never a static
/// instance; and no instance ends up anywhere else in the world.
#[test]
fn an_origin_move_costs_per_cell_and_moves_nothing() {
    let Some((device, mut scene, geometry)) = scene(16_384) else {
        return;
    };
    let old = at(FAR, 0.0, FAR);
    let new = at(FAR + 1024.0, 0.0, FAR + 512.0);
    scene.rebase(old);
    assert_eq!(scene.origin_revision(), 1);
    let mut next = stream(99);
    let mut statics = Vec::new();
    for cx in 0..6 {
        let (id, frame) = cell(&mut scene, cx, cx / 2);
        for _ in 0..500 {
            let desc = random_desc(&mut next, &frame, geometry);
            statics.push((desc, scene.spawn_static(id, desc).unwrap()));
        }
    }
    let mut movers = Vec::new();
    for i in 0..40 {
        let desc = InstanceDesc::new(geometry, at(FAR + 300.0 + f64::from(i), 41.0, FAR + 90.0));
        movers.push((desc, scene.spawn(desc).unwrap()));
    }
    scene.upload(&device).unwrap();
    let before = Columns::read(&device, &mut scene);

    scene.rebase(new);
    let shift = scene.last_rebase().unwrap();
    assert_eq!((shift.from, shift.to, shift.revision), (old, new, 2));
    assert_eq!(shift.delta(), Vec3::new(1024.0, 0.0, 512.0));
    let stats = scene.upload(&device).unwrap();
    assert_eq!(
        stats.uploaded_bytes,
        6 * STATIC_CELL_STRIDE + 40 * FULL_INSTANCE_BYTES,
        "six cell entries and the forty full instances' data; no record changes"
    );
    let after = Columns::read(&device, &mut scene);

    let mut worst = 0.0f64;
    let mut worst_truth = 0.0f64;
    for (desc, id) in statics.iter().chain(&movers) {
        let slot = scene.slot(*id).unwrap();
        let (a, b) = (before.world(slot, old), after.world(slot, new));
        worst = worst.max(distance(a, b));
        worst_truth = worst_truth.max(distance(b, desc.position.0));
        assert_eq!(
            after.rows(slot),
            &after.previous[slot as usize * 12..][..12],
            "the move is no motion: the previous transform moved too"
        );
    }
    println!(
        "a 1.1 km origin move: worst change of an instance's world position {:.1} µm, worst \
         error against f64 after it {:.1} µm",
        worst * 1.0e6,
        worst_truth * 1.0e6
    );
    // Both frames are within an f32 step at their distance from the origin (0.12 mm at 2 km).
    assert!(worst < 2.5e-4, "{worst} m");
    assert!(worst_truth < 1.5e-4, "{worst_truth} m");
    assert_matches_cpu(&device, &mut scene, 1.5e-4, "after the move");

    // Moving back gives the bits the scene had before: the GPU state is a function of the
    // origin, not of the path to it.
    scene.rebase(old);
    scene.upload(&device).unwrap();
    let back = Columns::read(&device, &mut scene);
    assert_eq!(back.transforms, before.transforms);
    assert_eq!(back.bounds, before.bounds);
    assert_eq!(back.info, before.info);
}

/// Every `GpuScene` call works on a compact instance; what a record cannot hold moves the
/// instance to the full layout, in the same slot, where the record was.
#[test]
fn changes_a_record_cannot_hold_make_the_instance_full() {
    let Some((device, mut scene, geometry)) = scene(4096) else {
        return;
    };
    scene.rebase(at(FAR, 0.0, FAR));
    let (id, frame) = cell(&mut scene, 0, 0);
    let mut next = stream(3);
    let ids: Vec<InstanceId> = (0..64)
        .map(|_| {
            scene
                .spawn_static(id, random_desc(&mut next, &frame, geometry))
                .unwrap()
        })
        .collect();
    scene.upload(&device).unwrap();

    // Kept compact: a material, flags and a geometry.
    let material = scene.add_material(MaterialParams::default());
    scene.set_material(ids[0], material).unwrap();
    scene
        .set_flags(ids[1], FLAG_CAST_SHADOW | FLAG_HIDDEN)
        .unwrap();
    scene.set_geometry(ids[2], geometry).unwrap();
    assert_eq!(scene.material_of(ids[0]), Some(material));
    assert_eq!(scene.flags(ids[1]), Some(FLAG_CAST_SHADOW | FLAG_HIDDEN));
    assert_eq!(scene.compact_len(), 64);
    assert!(scene.remove_material(material).is_err(), "still in use");

    // Made full: a move, overrides, a skin, flags past the record's twelve bits.
    let slot = scene.slot(ids[3]).unwrap();
    let was = scene.transform(ids[3]).unwrap().to_affine_rows();
    scene
        .set_transform(
            ids[3],
            at(FAR + 5.0, 41.0, FAR + 6.0),
            Quat::IDENTITY,
            Vec3::new(1.0, 2.0, 3.0),
        )
        .unwrap();
    assert_eq!(scene.is_compact(ids[3]), Some(false));
    assert_eq!(scene.slot(ids[3]), Some(slot), "it keeps its slot");
    scene
        .set_overrides(
            ids[4],
            euc_renderer::InstanceOverrides {
                tint: [1.0, 0.5, 0.25, 1.0],
                emissive: [0.0; 3],
            },
        )
        .unwrap();
    scene
        .set_overrides(ids[5], euc_renderer::InstanceOverrides::default())
        .unwrap();
    assert_eq!(scene.is_compact(ids[5]), Some(true), "the default is free");
    scene.set_flags(ids[6], 1 << 13).unwrap();
    assert_eq!(scene.compact_len(), 61);
    scene.upload(&device).unwrap();

    // The moved one shows motion this frame: its previous transform is where the record was.
    let columns = Columns::read(&device, &mut scene);
    let previous = &columns.previous[slot as usize * 12..][..12];
    for (a, b) in previous.iter().zip(was) {
        assert!((a - b).abs() < 1.0e-4, "{a} {b}");
    }
    assert_ne!(columns.rows(slot), previous);
    scene.end_frame();
    scene.upload(&device).unwrap();
    assert_matches_cpu(&device, &mut scene, 1.0e-4, "after the changes");

    // An instance that never fitted is full from the start, and still the cell's.
    let stretched = InstanceDesc {
        scale: Vec3::new(1.0, 3.0, 1.0),
        ..random_desc(&mut next, &frame, geometry)
    };
    let outside = InstanceDesc::new(geometry, at(FAR - 1.0, 40.0, FAR + 1.0));
    for desc in [stretched, outside] {
        let full = scene.spawn_static(id, desc).unwrap();
        assert_eq!(scene.is_compact(full), Some(false));
    }
    assert_eq!(scene.static_cell_len(id), Some(66));

    // The cell takes all of them with it, compact or not.
    let free = scene
        .spawn(InstanceDesc::new(geometry, at(FAR, 40.0, FAR)))
        .unwrap();
    assert_eq!(scene.remove_static_cell(id), 66);
    assert_eq!(scene.remove_static_cell(id), 0);
    assert_eq!((scene.len(), scene.compact_len()), (1, 0));
    assert!(scene.slot(free).is_some());
    assert!(scene.spawn_static(id, outside).is_err(), "the cell is gone");
    scene.upload(&device).unwrap();
    assert_matches_cpu(&device, &mut scene, 1.0e-4, "after the cell went");
}

/// Random spawns, despawns, moves, cell removals, growth past the first buffers and origin
/// moves, with what the GPU's accessors read checked against the CPU after every upload, with
/// the setting on and off.
#[test]
fn the_gpu_follows_every_change() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Mode {
        Gpu,
        Off,
    }
    for mode in [Mode::Gpu, Mode::Off] {
        let Some((device, mut scene, geometry)) = scene(6000) else {
            return;
        };
        match mode {
            Mode::Gpu => {}
            Mode::Off => scene.set_compact_static(false),
        }
        scene.rebase(at(FAR + 100.0, 30.0, FAR + 100.0));
        let mut next = stream(0xdead_beef_cafe);
        let mut cells: Vec<(StaticCellId, CellFrame, Vec<InstanceId>)> = Vec::new();
        let mut loose: Vec<InstanceId> = Vec::new();
        let mut compact_seen = 0;
        for step in 0..60 {
            let pick = (next() * 10.0) as u32;
            match pick {
                0 | 1 if cells.len() < 8 => {
                    let n = cells.len() as i32;
                    let (id, frame) = cell(&mut scene, n % 4, n / 4 + step % 3);
                    cells.push((id, frame, Vec::new()));
                }
                2..=5 if !cells.is_empty() => {
                    let c = (next() * cells.len() as f64) as usize;
                    let (id, frame, members) = &mut cells[c];
                    for _ in 0..(next() * 300.0) as u32 {
                        if scene.len() >= 5900 {
                            break;
                        }
                        let desc = random_desc(&mut next, frame, geometry);
                        members.push(scene.spawn_static(*id, desc).unwrap());
                    }
                }
                6 => {
                    for _ in 0..(next() * 20.0) as u32 {
                        let desc = InstanceDesc::new(
                            geometry,
                            at(FAR + next() * 500.0, 40.0, FAR + next() * 500.0),
                        );
                        loose.push(scene.spawn(desc).unwrap());
                    }
                }
                7 => {
                    // Despawn some statics and some loose ones, and move a few of each.
                    for (_, _, members) in &mut cells {
                        for _ in 0..members.len() / 6 {
                            let i = (next() * members.len() as f64) as usize;
                            scene.despawn(members.swap_remove(i));
                        }
                        if let Some(id) = members.first() {
                            scene
                                .teleport(
                                    *id,
                                    at(FAR + next() * 300.0, 45.0, FAR + next() * 300.0),
                                    rotation(&mut next),
                                    Vec3::new(1.0, 1.5, 1.0),
                                )
                                .unwrap();
                        }
                    }
                    for _ in 0..loose.len() / 4 {
                        let i = (next() * loose.len() as f64) as usize;
                        scene.despawn(loose.swap_remove(i));
                    }
                }
                8 if cells.len() > 2 => {
                    let c = (next() * cells.len() as f64) as usize;
                    let (id, _, members) = cells.swap_remove(c);
                    assert_eq!(scene.remove_static_cell(id), members.len() as u32);
                }
                _ => {
                    let o = at(
                        FAR + (next() - 0.5) * 3000.0,
                        next() * 100.0,
                        FAR + (next() - 0.5) * 3000.0,
                    );
                    scene.rebase(o);
                }
            }
            let stats = scene.upload(&device).unwrap();
            compact_seen = compact_seen.max(stats.compact_instances);
            assert_eq!(stats.instances, scene.len());
            // An f32 has 0.24 mm steps 2 to 4 km from the origin.
            assert_matches_cpu(
                &device,
                &mut scene,
                6.0e-4,
                &format!("{mode:?} step {step}"),
            );
            scene.end_frame();
        }
        println!(
            "{mode:?}: {} instances at the end, up to {compact_seen} compact, capacity {}",
            scene.len(),
            scene.capacity()
        );
        assert!(scene.capacity() > 1024, "the buffers grew");
        match mode {
            Mode::Off => assert_eq!(compact_seen, 0),
            _ => assert!(compact_seen > 1000),
        }
    }
}

// ---- Pictures ----

const WIDTH: u32 = 128;
const HEIGHT: u32 = 96;

/// A block of cubes in two cells, 100 km out, as static instances.
fn block(r: &mut Renderer, device: &Device) {
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let colours = [
        [0.8, 0.2, 0.2, 1.0],
        [0.2, 0.8, 0.2, 1.0],
        [0.2, 0.2, 0.8, 1.0],
        [0.8, 0.8, 0.2, 1.0],
    ]
    .map(|base_color| {
        scene.add_material(MaterialParams {
            base_color,
            ..MaterialParams::default()
        })
    });
    let mut next = stream(11);
    for cx in [-1, 0] {
        let (id, frame) = cell(scene, cx, 0);
        let edge = FAR;
        for i in 0..40u32 {
            // Close to the edge the two cells share, in front of the camera.
            let x = if cx < 0 {
                edge - 0.5 - next() * 5.0
            } else {
                edge + 0.5 + next() * 5.0
            };
            let s = 0.4 + next() as f32;
            let desc = InstanceDesc {
                position: at(x, 38.0 + next() * 5.0, FAR + 20.0 + next() * 6.0),
                rotation: rotation(&mut next),
                scale: Vec3::new(s, s, s),
                material: colours[i as usize % 4],
                ..InstanceDesc::new(geometry, frame.origin())
            };
            scene.spawn_static(id, desc).unwrap();
        }
    }
}

fn camera() -> View {
    View::perspective(
        ViewId(0),
        at(FAR + 2.0, 42.0, FAR + 34.0),
        1.0,
        WIDTH,
        HEIGHT,
    )
    .looking_at(at(FAR, 40.0, FAR + 23.0))
}

fn picture(device: &Device, r: &mut Renderer) -> Vec<u8> {
    let view = camera();
    r.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    })
    .expect("frame");
    let output = r.output(ViewId(0)).expect("an output");
    device.read_texture(output, 0, 0).expect("readback").bytes
}

fn renderer(compact: bool) -> Option<(Device, Renderer)> {
    let device = Device::headless_for_test()?;
    let desc = RendererDesc {
        settings: RendererSettings {
            compact_static: compact,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    block(&mut r, &device);
    Some((device, r))
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
        .count()
}

/// The frame drawn right after the origin moves, and the one after it, are the frames a
/// renderer that had that origin all along draws: nothing jumps and nothing is left behind.
#[test]
fn the_frame_after_an_origin_move_is_the_frame_without_one() {
    let Some((device, mut moved)) = renderer(true) else {
        return;
    };
    let Some((still_device, mut still)) = renderer(true) else {
        return;
    };
    // The policy's origin before the move, 1.9 km from the camera, and the grid point after.
    let old = at(FAR - 1024.0, 0.0, FAR - 1536.0);
    let new = at(FAR, 0.0, FAR);
    moved.set_origin(Some(old));
    still.set_origin(Some(new));
    picture(&device, &mut moved);
    let before = picture(&device, &mut moved);
    moved.set_origin(Some(new));
    let on_the_move = picture(&device, &mut moved);
    let settled = picture(&device, &mut moved);
    assert_eq!(moved.scene().origin(), new);
    assert_eq!(moved.scene().origin_revision(), 2);

    picture(&still_device, &mut still);
    let reference = picture(&still_device, &mut still);

    let background = &reference[..4];
    let drawn = reference.chunks(4).filter(|p| *p != background).count();
    assert!(drawn > 800, "{drawn} pixels drawn");
    assert_eq!(on_the_move, reference, "the frame of the move");
    assert_eq!(settled, reference, "the frame after the move");
    // Across the move, a pixel on an edge may change by a rounding step of the old frame.
    let jumped = differing(&before, &on_the_move);
    println!("{drawn} pixels drawn, {jumped} changed across the move");
    assert!(jumped <= 8, "{jumped} pixels changed across the move");
}

/// The compact layout draws what the full layout draws.
#[test]
fn compact_and_full_layouts_draw_the_same_picture() {
    let Some((device, mut compact)) = renderer(true) else {
        return;
    };
    let Some((full_device, mut full)) = renderer(false) else {
        return;
    };
    assert_eq!(compact.scene().compact_len(), 80);
    assert_eq!(full.scene().compact_len(), 0);
    for r in [&mut compact, &mut full] {
        r.set_origin(Some(at(FAR, 0.0, FAR)));
    }
    let a = picture(&device, &mut compact);
    let b = picture(&full_device, &mut full);
    let background = &a[..4];
    let drawn = a.chunks(4).filter(|p| *p != background).count();
    let changed = differing(&a, &b);
    println!("{drawn} pixels drawn, {changed} differ between the layouts");
    assert!(drawn > 800);
    // 0.008 degrees of rotation moves the corner of a 1.4 m cube by 0.1 mm.
    assert!(changed <= 12, "{changed} pixels differ");
}
