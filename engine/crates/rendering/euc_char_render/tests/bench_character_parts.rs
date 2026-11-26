//! `bench_character_parts` (CHAR-22): what moving characters of several materials costs. Every
//! frame moves every character with `Characters::set_transform` and uploads the scene, for
//! `CHARACTERS` characters whose mesh has three parts, each part with its own material
//! (CHAR-19), against the same characters with one part (the floor). The CPU time of the moves,
//! the upload and `end_frame` is timed, and the bytes and transforms each frame uploads
//! recorded. Run it by hand optimised:
//! `cargo test --release -p euc_char_render --test bench_character_parts -- --ignored --nocapture`.

use euc_char_render::{CharacterDesc, CharacterId, Characters};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{GpuScene, MaterialId, MaterialParams, MeshData};
use euc_rhi::Device;

/// Characters in the timed rows.
const CHARACTERS: u32 = 1024;

fn at(i: u32, frame: u32) -> WorldPos {
    WorldPos(DVec3::new(
        f64::from(i % 32) * 4.0 + f64::from(frame % 7) * 0.01,
        0.0,
        f64::from(i / 32) * 4.0,
    ))
}

/// A skinned mesh of `parts` boxes stacked up, each its own submesh, all on joint 0.
fn mesh(parts: u32) -> MeshData {
    let mut out = MeshData::default();
    for k in 0..parts {
        let mut part = MeshData::cube(0.3);
        for p in &mut part.positions {
            p[1] += k as f32 * 0.6;
        }
        let base = out.positions.len() as u32;
        let first = out.indices.len() as u32;
        out.positions.extend(&part.positions);
        out.normals.extend(&part.normals);
        out.uvs.extend(&part.uvs);
        out.tangents
            .extend(vec![[1.0, 0.0, 0.0, 1.0]; part.positions.len()]);
        out.indices.extend(part.indices.iter().map(|i| i + base));
        out.submeshes.push(first..out.indices.len() as u32);
    }
    out.joints = vec![[0; 4]; out.positions.len()];
    out.weights = vec![[1.0, 0.0, 0.0, 0.0]; out.positions.len()];
    out
}

struct Crowd {
    scene: GpuScene,
    characters: Characters,
    ids: Vec<CharacterId>,
    frame: u32,
}

fn crowd(device: &Device, parts: u32, count: u32) -> Crowd {
    let mut scene = GpuScene::new(device, count * parts).expect("scene");
    let characters = Characters::default();
    let mesh = characters
        .add_mesh(device, &mut scene, &mesh(parts))
        .unwrap();
    let materials: Vec<MaterialId> = (0..parts)
        .map(|_| scene.add_material(MaterialParams::default()))
        .collect();
    let ids = (0..count)
        .map(|i| {
            let desc = CharacterDesc::new(mesh, materials[0], at(i, 0));
            characters
                .spawn_parts(&mut scene, desc, &materials)
                .unwrap()
        })
        .collect();
    scene.upload(device).expect("upload");
    scene.end_frame();
    Crowd {
        scene,
        characters,
        ids,
        frame: 0,
    }
}

impl Crowd {
    /// One frame: every character moves, the scene uploads and the frame ends. Returns the
    /// bytes and transforms uploaded.
    fn frame(&mut self, device: &Device) -> (u64, u32) {
        self.frame += 1;
        for (i, &id) in self.ids.iter().enumerate() {
            self.characters
                .set_transform(
                    &mut self.scene,
                    id,
                    at(i as u32, self.frame),
                    Quat::IDENTITY,
                    Vec3::ONE,
                )
                .unwrap();
        }
        let stats = self.scene.upload(device).expect("upload");
        self.scene.end_frame();
        (stats.uploaded_bytes, stats.uploaded_transforms)
    }
}

/// A character of three parts uploads one transform a frame, as a character of one part does.
#[test]
fn moving_characters_upload_one_transform_each_whatever_their_parts() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let n = 16;
    let rows: Vec<(u32, u32, u32)> = [1, 3]
        .into_iter()
        .map(|parts| {
            let mut c = crowd(&device, parts, n);
            c.frame(&device);
            let (_, transforms) = c.frame(&device);
            (parts, transforms, c.scene.len() as u32)
        })
        .collect();
    assert_eq!(rows, vec![(1, n, n), (3, n, n * 3)]);
}

fn bench(name: &str, parts: u32) {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut c = crowd(&device, parts, CHARACTERS);
    let mut bytes = Vec::new();
    let mut transforms = 0;
    euc_verify_harness::bench::measure(name, || {
        let (b, t) = c.frame(&device);
        bytes.push(b as f64);
        transforms = t;
    });
    euc_verify_harness::bench::record(&format!("{name}_bytes"), "B", &bytes);
    println!(
        "{CHARACTERS} characters of {parts} parts: {} slots, {transforms} transforms and {} bytes a frame",
        c.scene.len(),
        bytes.last().copied().unwrap_or(0.0)
    );
}

/// Characters of three parts, each with its own material.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_character_parts_three() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_char_render::bench_character_parts_three", 3);
}

/// The same characters with one part.
#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_character_parts_one() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    bench("euc_char_render::bench_character_parts_one", 1);
}
