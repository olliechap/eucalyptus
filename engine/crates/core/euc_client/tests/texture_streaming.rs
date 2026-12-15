//! A spawned scene's large textures stream their finer mips by distance from the camera
//! (IO-27), on a headless GPU device. Skips without an adapter.

#![cfg(feature = "world")]

use std::path::PathBuf;

use euc_asset_db::{AssetDb, DbSettings};
use euc_asset_pipeline::{encode_png, make_glb, CookMode, CookTarget, Cooker, PipelineSettings};
use euc_client::{Camera, Client, ClientDesc, ContentSource, SceneOptions};
use euc_math::{DVec3, WorldPos};

const SCENE: &str = "props/panel.glb";

/// A one-metre quad facing +Z drawn with an embedded `side`-pixel PNG as its base colour.
fn textured_quad_glb(side: u32) -> Vec<u8> {
    let texels: Vec<u8> = (0..side * side)
        .flat_map(|i| [(i * 5) as u8, 255 - (i / 7) as u8, (i * 3) as u8, 255])
        .collect();
    let positions: [[f32; 3]; 4] = [
        [-0.5, -0.5, 0.0],
        [0.5, -0.5, 0.0],
        [0.5, 0.5, 0.0],
        [-0.5, 0.5, 0.0],
    ];
    let normals = [[0.0f32, 0.0, 1.0]; 4];
    let uvs: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut view = |bin: &mut Vec<u8>, bytes: Vec<u8>| {
        let offset = bin.len();
        bin.extend_from_slice(&bytes);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}}}"#,
            bytes.len()
        ));
        views.len() - 1
    };
    let floats3 = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
    let p = view(&mut bin, floats3(&positions));
    let n = view(&mut bin, floats3(&normals));
    let t = view(
        &mut bin,
        uvs.iter().flatten().flat_map(|x| x.to_le_bytes()).collect(),
    );
    let i = view(
        &mut bin,
        indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
    );
    let png = view(&mut bin, encode_png(side, side, &texels).unwrap());
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"panel","mesh":0}}],
"meshes":[{{"name":"panel","primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],
"materials":[{{"name":"painted","pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},"metallicFactor":0.0}}}}],
"textures":[{{"source":0}}],
"images":[{{"bufferView":{png},"mimeType":"image/png"}}],
"accessors":[
  {{"bufferView":{p},"componentType":5126,"count":4,"type":"VEC3","min":[-0.5,-0.5,0.0],"max":[0.5,0.5,0.0]}},
  {{"bufferView":{n},"componentType":5126,"count":4,"type":"VEC3"}},
  {{"bufferView":{t},"componentType":5126,"count":4,"type":"VEC2"}},
  {{"bufferView":{i},"componentType":5125,"count":6,"type":"SCALAR"}}],
"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        views.join(","),
        bin.len()
    );
    make_glb(json.as_bytes(), &bin)
}

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "euc-texture-streaming-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/props")).unwrap();
        std::fs::write(dir.join("content").join(SCENE), textured_quad_glb(256)).unwrap();
        Self(dir)
    }

    fn content(&self) -> PathBuf {
        self.0.join("content")
    }

    /// A cook that splits textures with mips above 128 pixels into levels (IO-06).
    fn package(&self) -> PathBuf {
        let settings = PipelineSettings {
            local_parallelism: 2,
            ddc_local_max_gb: 1,
            stream_tail_px: 128,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&self.0, &self.content(), settings).unwrap();
        let mut db = AssetDb::open(&self.content(), DbSettings::default()).unwrap();
        let out = self.0.join("cooked");
        let report = cooker
            .cook(
                &mut db,
                &CookTarget::pc_client(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        for source in &report.sources {
            assert!(
                source.error.is_none(),
                "{}: {:?}",
                source.path,
                source.error
            );
        }
        out.join("pc-client")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn client(content: ContentSource) -> Client {
    let mut desc = ClientDesc::new("Texture streaming", "texture-streaming");
    desc.width = 128;
    desc.height = 128;
    desc.content = Some(content);
    Client::headless_for_test(desc).unwrap()
}

/// Draws from `z` metres in front of the panel until the panel's texture holds `levels`.
fn settle_at(client: &mut Client, z: f64, levels: u8) {
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 0.0, z)),
        WorldPos::ORIGIN,
        50f32.to_radians(),
    );
    for _ in 0..2000 {
        client.time += 1.0 / 60.0;
        client.render(&camera, None).unwrap();
        let state = client.streamed_texture_level(SCENE, 0).unwrap();
        if state.resident == levels && state.in_flight == 0 {
            return;
        }
        std::thread::yield_now();
    }
    panic!(
        "at {z} m the texture holds {:?}, not {levels} levels",
        client.streamed_texture_level(SCENE, 0)
    );
}

#[test]
fn a_spawned_scene_streams_its_large_texture_by_distance() {
    if euc_rhi::Device::headless_for_test().is_none() {
        return;
    }
    let project = Project::new("near-far");
    let mut client = client(ContentSource::at(project.package()));
    client.features.wait_for_materials();
    let options = SceneOptions::at(WorldPos::ORIGIN);
    let panel = client.spawn_scene(SCENE, &options).unwrap();
    assert!(panel.skipped.is_empty(), "{:?}", panel.skipped);
    assert_eq!(client.texture_streaming().textures, 1);

    // Far away the tail is enough: nothing uploads again.
    settle_at(&mut client, 1000.0, 1);
    let far = client.texture_streaming();
    assert_eq!(
        (far.streaming, far.uploads, far.failures),
        (1, 0, 0),
        "{far:?}"
    );
    assert_eq!(client.streamed_texture_level(SCENE, 0).unwrap().levels, 2);

    // Close up the full-size mip comes in and the texture uploads at 256.
    settle_at(&mut client, 1.2, 2);
    let near = client.texture_streaming();
    assert_eq!((near.resident_levels, near.uploads), (2, 1), "{near:?}");

    // Far again it drops back to its tail.
    settle_at(&mut client, 1000.0, 1);
    let back = client.texture_streaming();
    assert_eq!((back.resident_levels, back.uploads), (1, 2), "{back:?}");

    // A despawn takes it out of the streamer.
    panel.despawn(client.renderer.scene_mut());
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 0.0, 3.0)),
        WorldPos::ORIGIN,
        50f32.to_radians(),
    );
    client.render(&camera, None).unwrap();
    assert_eq!(client.texture_streaming().streaming, 0);
    assert!(client.streamed_texture_level(SCENE, 0).is_none());
    assert_eq!(client.texture_streaming().failures, 0);
}

#[test]
fn a_folder_scene_streams_nothing() {
    if euc_rhi::Device::headless_for_test().is_none() {
        return;
    }
    let project = Project::new("folder");
    let mut client = client(ContentSource::Folder(project.content()));
    let panel = client
        .spawn_scene(SCENE, &SceneOptions::at(WorldPos::ORIGIN))
        .unwrap();
    assert!(panel.skipped.is_empty(), "{:?}", panel.skipped);
    assert_eq!(client.texture_streaming().textures, 0);
    assert!(client.streamed_texture_level(SCENE, 0).is_none());
}
