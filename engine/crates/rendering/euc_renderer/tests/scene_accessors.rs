//! The GPU scene's accessors (REND-32): every shader reads an instance through the functions in
//! `SCENE_WGSL`, never the per-instance bindings, and those functions give what the scene stored.
//! GPU tests return early when there is no adapter.

use std::path::{Path, PathBuf};

use euc_math::{CellFrame, DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    scene_layout_desc, GpuInstance, GpuScene, InstanceDesc, InstanceOverrides, Mat4Ext, MaterialId,
    MaterialParams, MeshData, FLAG_CAST_SHADOW, FLAG_HIDDEN, FLAG_MIRRORED, FLAG_NO_DECALS,
    SCENE_STORAGE_BUDGET, SCENE_STORAGE_BUFFERS,
};
use euc_rhi::{BindingType, Device, ShaderStages};

/// The packed instance binding of `SCENE_WGSL` and its private table readers (REND-48). Only the
/// accessors in that prelude name them.
const COLUMNS: [&str; 4] = ["scene_data", "scene_record", "scene_full", "scene_cell"];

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

/// True when `text` has `name` as a whole identifier.
fn names(text: &str, name: &str) -> bool {
    let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(name).any(|(at, _)| {
        !ident(text[..at].chars().next_back()) && !ident(text[at + name.len()..].chars().next())
    })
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
            if names(&text, column) {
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

/// The scene keeps to its storage budget (REND-48): at most [`SCENE_STORAGE_BUDGET`] storage
/// buffers in any one stage, so every pass that binds it has five of WebGPU's eight left for its
/// own; and the prelude declares the bindings the layout has.
#[test]
fn the_scene_takes_at_most_three_storage_buffers_a_stage() {
    const { assert!(SCENE_STORAGE_BUDGET <= 3) };
    let layout = scene_layout_desc();
    for (name, stage) in [
        ("vertex", ShaderStages::VERTEX),
        ("fragment", ShaderStages::FRAGMENT),
        ("compute", ShaderStages::COMPUTE),
    ] {
        let storage = layout
            .entries
            .iter()
            .filter(|e| matches!(e.ty, BindingType::StorageBuffer { .. }))
            .filter(|e| e.visibility.contains(stage))
            .map(|e| e.count.unwrap_or(1))
            .sum::<u32>();
        assert!(
            storage <= SCENE_STORAGE_BUDGET,
            "{name}: {storage} storage buffers, over the budget of {SCENE_STORAGE_BUDGET}"
        );
    }
    assert_eq!(layout.entries.len() as u32, SCENE_STORAGE_BUFFERS);
    let prelude = euc_renderer::shaders::SCENE_WGSL;
    let declared = prelude.matches("@group(1) @binding(").count() as u32;
    assert_eq!(declared, SCENE_STORAGE_BUFFERS);
    assert_eq!(
        prelude.matches("var<storage").count() as u32,
        SCENE_STORAGE_BUFFERS
    );
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn bits(values: &[f32]) -> Vec<u32> {
    values.iter().map(|v| v.to_bits()).collect()
}

/// The accessors give what the scene holds for every slot: a full instance's values bit for bit,
/// a compact instance's decoded in place within an `f32` step of the CPU's `f64` decode, and
/// for both the flags (mirroring included), material, tint and emission.
#[test]
fn the_accessors_give_what_the_scene_stored() {
    let Some(device) = Device::headless_for_test() else {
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
    // The start form a page uses lands the same instances on a later poll (RHI-35).
    let mut pending = scene.start_read_instances(&device).unwrap();
    let started = std::time::Instant::now();
    let landed = loop {
        device.poll();
        if let Some(result) = pending.try_take() {
            break result.unwrap();
        }
        assert!(
            started.elapsed().as_secs() < 30,
            "the instances never landed"
        );
        std::thread::yield_now();
    };
    assert_eq!(landed, read);
    let n = scene.len() as usize;
    assert_eq!(read.len(), n);
    assert!(scene.stats().compact_instances >= 19);
    let moved = scene.slot(ids[7]).unwrap() as usize;
    let mut compact = 0;
    for (slot, got) in read.iter().enumerate() {
        let GpuInstance {
            transform,
            previous,
            sphere,
            info,
            tint,
            emission,
        } = *got;
        let id = scene.slot_instance(slot as u32).unwrap();
        let cpu = scene.transform(id).unwrap().to_affine_rows();
        let (centre, radius) = scene.bounds(id).unwrap();
        let cpu_sphere = [centre.x, centre.y, centre.z, radius];
        if scene.is_compact(id).unwrap() {
            // Decoded in place on the GPU: within an f32 step of the CPU's f64 decode.
            compact += 1;
            for (c, g) in cpu.iter().zip(transform) {
                assert!((c - g).abs() < 1.0e-4, "slot {slot}: {cpu:?} {transform:?}");
            }
            for (c, g) in cpu_sphere.iter().zip(sphere) {
                assert!(
                    (c - g).abs() < 1.0e-4,
                    "slot {slot}: {cpu_sphere:?} {sphere:?}"
                );
            }
            assert_eq!(bits(&previous), bits(&transform), "slot {slot} never moves");
        } else {
            // What the CPU wrote, bit for bit.
            assert_eq!(bits(&transform), bits(&cpu), "slot {slot}");
            assert_eq!(bits(&sphere), bits(&cpu_sphere), "slot {slot}");
            if slot == moved {
                // Spawned 21 m east of the far corner; the origin is 60 m east of it.
                assert_eq!(previous[3], -39.0);
            } else {
                assert_eq!(bits(&previous), bits(&transform), "slot {slot}");
            }
        }
        let overrides = scene.overrides(id).unwrap_or_default();
        assert_eq!(tint, overrides.tint, "slot {slot}");
        assert_eq!(emission, overrides.emissive, "slot {slot}");
        let (_, geometry, flags) = scene.draw_items().nth(slot).unwrap();
        assert_eq!(info[0], geometry.0, "slot {slot}");
        assert_eq!(
            info[1],
            scene.slot_material(slot as u32).unwrap().0,
            "slot {slot}"
        );
        assert_eq!(info[2], flags, "slot {slot}");
        assert_eq!(
            info[2] & !FLAG_MIRRORED,
            scene.flags(id).unwrap(),
            "slot {slot}"
        );
        assert_eq!(info[2] & FLAG_MIRRORED != 0, id == mirrored, "slot {slot}");
        assert_eq!(info[3], u32::MAX, "slot {slot}: no skin");
    }
    assert_eq!(compact, scene.compact_len());
    let tinted = scene.slot(ids[3]).unwrap() as usize;
    assert_eq!(read[tinted].tint, tint.tint);
}
