//! The GPU scene's accessors (REND-32): every shader reads an instance through the functions in
//! `SCENE_WGSL`, never the per-instance bindings, and those functions give what the scene stored.
//! GPU tests return early when there is no adapter.

use std::path::{Path, PathBuf};

use euc_math::{CellFrame, DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    GpuInstance, GpuScene, InstanceDesc, InstanceOverrides, MaterialId, MaterialParams, MeshData,
    FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_MIRRORED, FLAG_NO_DECALS,
};
use euc_rhi::Device;

/// The per-instance bindings of `SCENE_WGSL`. Only the accessors in that prelude name them.
const COLUMNS: [&str; 5] = [
    "scene_transforms",
    "scene_prev_transforms",
    "scene_bounds",
    "scene_info",
    "scene_overrides",
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "wgsl") {
            out.push(path);
        }
    }
}

/// Every engine crate reads instances through the accessors: no source outside the scene
/// prelude names a per-instance binding, so the scene can change how it stores an instance
/// (compact records read in place) without touching a feature's shaders.
#[test]
fn no_shader_outside_the_scene_prelude_reads_a_column() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    sources(&crates, &mut files);
    assert!(files.len() > 100, "found {} sources", files.len());
    let this = Path::new(file!()).file_name().unwrap();
    let mut readers = Vec::new();
    for file in &files {
        let name = file.file_name().unwrap();
        let prelude = file.ends_with("euc_renderer/src/shaders.rs");
        if prelude || name == this {
            continue;
        }
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for column in COLUMNS {
            if text.contains(column) {
                readers.push(format!("{} names {column}", file.display()));
            }
        }
    }
    assert!(readers.is_empty(), "{readers:#?}");
    let prelude = euc_renderer::shaders::SCENE_WGSL;
    for column in COLUMNS {
        assert!(prelude.contains(column), "{column}");
    }
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn words(device: &Device, buffer: euc_rhi::Buffer, count: u64) -> Vec<u32> {
    device
        .read_buffer(buffer, 0, count * 4)
        .expect("readback")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

/// The accessors give, bit for bit, what the scene wrote for every slot: compact and full
/// instances, a mirrored one, hidden and decal flags, a material and overrides.
#[test]
fn the_accessors_give_what_the_scene_stored() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let mut scene = GpuScene::new(&device, 4096).unwrap();
    if !GpuScene::bindable(&device) {
        return;
    }
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams::default());
    let far = 100_000.0;
    scene.rebase(at(far + 60.0, 10.0, far + 40.0));
    let frame = CellFrame::new(at(far, 40.0, far), 128.0).unwrap();
    let cell = scene.add_static_cell(frame).unwrap();
    let mut ids = Vec::new();
    for i in 0..40 {
        let f = f64::from(i);
        let desc = InstanceDesc {
            position: at(far + 3.0 * f, 40.0 + f, far + 2.0 * f),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.1 * i as f32),
            scale: Vec3::new(
                1.0 + 0.05 * i as f32,
                1.0 + 0.05 * i as f32,
                1.0 + 0.05 * i as f32,
            ),
            material: if i % 3 == 0 {
                material
            } else {
                MaterialId::DEFAULT
            },
            flags: if i % 5 == 0 {
                FLAG_NO_DECALS
            } else {
                FLAG_CAST_SHADOW
            },
            ..InstanceDesc::new(geometry, frame.origin())
        };
        ids.push(if i % 2 == 0 {
            scene.spawn_static(cell, desc).unwrap()
        } else {
            scene.spawn(desc).unwrap()
        });
    }
    let mirrored = scene
        .spawn(InstanceDesc {
            scale: Vec3::new(-1.0, 1.0, 1.0),
            ..InstanceDesc::new(geometry, at(far + 9.0, 41.0, far + 7.0))
        })
        .unwrap();
    let tint = InstanceOverrides {
        tint: [0.5, 0.25, 1.0, 0.75],
        emissive: [2.0, 0.0, 0.5],
    };
    scene.set_overrides(ids[3], tint).unwrap();
    scene.set_flags(ids[5], FLAG_HIDDEN).unwrap();
    scene.upload(&device).unwrap();
    // One frame later: previous transforms of moved instances catch up.
    scene
        .set_transform(
            ids[7],
            at(far + 1.0, 40.0, far + 1.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    scene.upload(&device).unwrap();

    let read = scene.read_instances(&device).unwrap();
    let n = u64::from(scene.len());
    assert_eq!(read.len() as u64, n);
    assert!(scene.stats().compact_instances >= 19);
    let [transforms, previous, bounds, info] = scene.instance_buffers();
    let transforms = words(&device, transforms, n * 12);
    let previous = words(&device, previous, n * 12);
    let bounds = words(&device, bounds, n * 4);
    let info = words(&device, info, n * 4);
    for (slot, got) in read.iter().enumerate() {
        let GpuInstance {
            transform,
            previous: prev,
            sphere,
            info: got_info,
            tint: got_tint,
            emission,
        } = *got;
        assert_eq!(
            bits(&transform),
            transforms[slot * 12..][..12],
            "slot {slot}"
        );
        assert_eq!(bits(&prev), previous[slot * 12..][..12], "slot {slot}");
        assert_eq!(bits(&sphere), bounds[slot * 4..][..4], "slot {slot}");
        assert_eq!(got_info, info[slot * 4..][..4], "slot {slot}");
        let id = scene.slot_instance(slot as u32).unwrap();
        let overrides = scene.overrides(id).unwrap_or_default();
        assert_eq!(got_tint, overrides.tint, "slot {slot}");
        assert_eq!(emission, overrides.emissive, "slot {slot}");
        let flags = scene.flags(id).unwrap();
        assert_eq!(got_info[2] & !FLAG_MIRRORED, flags, "slot {slot}");
        assert_eq!(
            got_info[2] & FLAG_MIRRORED != 0,
            id == mirrored,
            "slot {slot}"
        );
    }
    let tinted = scene.slot(ids[3]).unwrap() as usize;
    assert_eq!(read[tinted].tint, tint.tint);
}
