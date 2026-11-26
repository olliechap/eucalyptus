//! `bench_model_parts` (REND-38): what moving multi-material props costs when a model's parts
//! share one transform. Every frame moves every prop and uploads the scene, for `PROPS` props
//! of three parts spawned with `GpuScene::spawn_parts` (one move and one 144-byte transform a
//! prop), against the same props as three separate instances (REND-37's cost before REND-38:
//! three moves and three transforms) and as one part each (the floor). The CPU time of the
//! moves, the upload and `end_frame` is timed, and the bytes each frame uploads recorded. Run it
//! by hand optimised:
//! `cargo test --release -p euc_renderer --test bench_model_parts -- --ignored --nocapture`.
//!
//! The parts still take a GPU-scene slot and a record each, since each draws with its own
//! material; what they share is the transform, the bounds, the overrides and the palette.

use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData,
    FULL_INSTANCE_BYTES, STATIC_INSTANCE_BYTES,
};
use euc_rhi::Device;

/// Props in the timed rows.
const PROPS: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Layout {
    /// Three parts sharing one transform.
    Shared,
    /// Three instances moved one by one.
    Separate,
    /// One part a prop.
    Single,
}

fn at(i: u32, frame: u32) -> WorldPos {
    WorldPos(DVec3::new(
        f64::from(i % 64) * 4.0 + f64::from(frame % 7) * 0.01,
        1.0,
        f64::from(i / 64) * 4.0,
    ))
}

struct Props {
    scene: GpuScene,
    /// The instances each frame moves: one a prop, or three for `Separate`.
    moved: Vec<InstanceId>,
    frame: u32,
}

fn props(device: &Device, layout: Layout, props: u32) -> Props {
    let mut scene = GpuScene::new(device, props * 3).expect("scene");
    let geometries: Vec<GeometryId> = (0..3)
        .map(|k| {
            let mut mesh = MeshData::cube(0.5);
            for p in &mut mesh.positions {
                p[1] += k as f32;
            }
            let handle = scene.meshes_mut().upload(device, &mesh).unwrap();
            scene.meshes_mut().single(handle).unwrap()
        })
        .collect();
    let materials: Vec<MaterialId> = (0..3)
        .map(|_| scene.add_material(MaterialParams::default()))
        .collect();
    let parts: Vec<(GeometryId, MaterialId)> = geometries
        .iter()
        .copied()
        .zip(materials.iter().copied())
        .collect();
    let mut moved = Vec::new();
    for i in 0..props {
        let desc = InstanceDesc::new(geometries[0], at(i, 0));
        match layout {
            Layout::Shared => moved.push(scene.spawn_parts(desc, &parts).unwrap()[0]),
            Layout::Separate => {
                for &(geometry, material) in &parts {
                    moved.push(
                        scene
                            .spawn(InstanceDesc {
                                geometry,
                                material,
                                ..desc
                            })
                            .unwrap(),
                    );
                }
            }
            Layout::Single => moved.push(scene.spawn(desc).unwrap()),
        }
    }
    scene.upload(device).expect("upload");
    scene.end_frame();
    Props {
        scene,
        moved,
        frame: 0,
    }
}

impl Props {
    /// One frame: every prop moves, the scene uploads and the frame ends. Returns the bytes
    /// and transforms uploaded.
    fn frame(&mut self, device: &Device, layout: Layout) -> (u64, u32) {
        self.frame += 1;
        let per_prop = if layout == Layout::Separate { 3 } else { 1 };
        for (n, &id) in self.moved.iter().enumerate() {
            let prop = n as u32 / per_prop;
            self.scene
                .set_transform(id, at(prop, self.frame), Quat::IDENTITY, Vec3::ONE)
                .unwrap();
        }
        let stats = self.scene.upload(device).expect("upload");
        self.scene.end_frame();
        (stats.uploaded_bytes, stats.uploaded_transforms)
    }
}

#[test]
fn shared_parts_upload_one_transform_a_prop() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let n = 64u32;
    let mut rows = Vec::new();
    for layout in [Layout::Shared, Layout::Separate, Layout::Single] {
        let mut p = props(&device, layout, n);
        // A frame of moves after a still frame, then a steady frame.
        p.frame(&device, layout);
        let (bytes, transforms) = p.frame(&device, layout);
        rows.push((layout, bytes, transforms, p.scene.len()));
    }
    let entry = FULL_INSTANCE_BYTES + STATIC_INSTANCE_BYTES;
    let n64 = u64::from(n);
    // A moved prop marks one record, its first part's. Records closer than the upload's
    // coalescing gap go as one range, so the shared row also writes the 2 records between each
    // moved one: 32 bytes a part, against 144 for each separate part's transform.
    let shared = n64 * FULL_INSTANCE_BYTES + (n64 * 3 - 2) * STATIC_INSTANCE_BYTES;
    assert_eq!(
        rows,
        vec![
            (Layout::Shared, shared, n, n * 3),
            (Layout::Separate, n64 * 3 * entry, n * 3, n * 3),
            (Layout::Single, n64 * entry, n, n),
        ],
        "three shared parts move as one transform a prop"
    );
    assert!(shared * 2 < n64 * 3 * entry);
}

fn bench(name: &str, layout: Layout) {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut p = props(&device, layout, PROPS);
    let mut bytes = Vec::new();
    euc_verify_harness::bench::measure(name, || {
        bytes.push(p.frame(&device, layout).0 as f64);
    });
    euc_verify_harness::bench::record(&format!("{name}_bytes"), "B", &bytes);
    println!(
        "{PROPS} props, {layout:?}: {} slots, {} bytes a frame",
        p.scene.len(),
        bytes.last().copied().unwrap_or(0.0)
    );
}

/// Three-part props sharing one transform.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_model_parts_shared() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_renderer::bench_model_parts_shared", Layout::Shared);
}

/// The same props as three instances each, moved one by one.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_model_parts_separate() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_renderer::bench_model_parts_separate", Layout::Separate);
}

/// The same props as one part each.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_model_parts_single() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_renderer::bench_model_parts_single", Layout::Single);
}
