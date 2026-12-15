//! LGT-50: a cooked scene's meshes carry their distance fields and surface cards into the
//! lighting feature. `Client::spawn_scene` on a playtest package registers each static mesh's
//! cooked field and cards as a GI mesh, places a GI instance per node, captures its cards
//! through the scene's own materials on the GPU, and moves and removes the instances with the
//! scene. A content folder is not cooked, so its scenes have no GI meshes.

#![cfg(feature = "world")]

use std::path::PathBuf;

use euc_asset_db::{AssetDb, DbSettings};
use euc_asset_pipeline::{encode_png, make_glb, CookMode, CookTarget, Cooker, PipelineSettings};
use euc_client::{Camera, Client, ClientDesc, ContentSource, SceneOptions};
use euc_lighting::{AoMethod, GiMethod, LightDesc, LightingSettings};
use euc_lighting_bake::MeshGiProcessor;
use euc_math::{DVec3, Quat, Vec3, WorldPos};

/// A unit box of two primitives: its ±X faces a flat red, the other four a white material
/// with a green texture. The CPU capture knows only the factors (white), so a green card texel
/// was captured through the material on the GPU.
fn box_glb() -> Vec<u8> {
    // Each face: its normal axis and sign; four corners wound counter-clockwise from outside.
    let face = |axis: usize, sign: f32| -> [[f32; 3]; 4] {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let corner = |a: f32, b: f32| {
            let mut p = [0.0; 3];
            p[axis] = 0.5 * sign;
            p[u] = 0.5 * a;
            p[v] = 0.5 * b;
            p
        };
        if sign > 0.0 {
            [
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ]
        } else {
            [
                corner(-1.0, -1.0),
                corner(-1.0, 1.0),
                corner(1.0, 1.0),
                corner(1.0, -1.0),
            ]
        }
    };
    let faces = [
        (0, 1.0),
        (0, -1.0),
        (1, 1.0),
        (1, -1.0),
        (2, 1.0),
        (2, -1.0),
    ];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
    for (k, &(axis, sign)) in faces.iter().enumerate() {
        let base = positions.len() as u32;
        positions.extend(face(axis, sign));
        let mut n = [0.0; 3];
        n[axis] = sign;
        normals.extend([n; 4]);
        uvs.extend([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        indices[usize::from(k >= 2)].extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut view = |bin: &mut Vec<u8>, bytes: Vec<u8>| {
        let offset = bin.len();
        bin.extend_from_slice(&bytes);
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}}}"#,
            bytes.len()
        ));
        views.len() - 1
    };
    let floats = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
    let p = view(&mut bin, floats(&positions));
    let n = view(&mut bin, floats(&normals));
    let i0 = view(
        &mut bin,
        indices[0].iter().flat_map(|i| i.to_le_bytes()).collect(),
    );
    let i1 = view(
        &mut bin,
        indices[1].iter().flat_map(|i| i.to_le_bytes()).collect(),
    );
    let t = view(
        &mut bin,
        uvs.iter().flatten().flat_map(|x| x.to_le_bytes()).collect(),
    );
    let green: Vec<u8> = (0..16).flat_map(|_| [13, 231, 13, 255]).collect();
    let png = view(&mut bin, encode_png(4, 4, &green).unwrap());
    let count = positions.len();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"crate","mesh":0}}],
"meshes":[{{"name":"crate","primitives":[
  {{"attributes":{{"POSITION":0,"NORMAL":1}},"indices":2,"material":0}},
  {{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":4}},"indices":3,"material":1}}]}}],
"materials":[
  {{"name":"red","pbrMetallicRoughness":{{"baseColorFactor":[0.8,0.05,0.05,1.0],"metallicFactor":0.0}}}},
  {{"name":"painted","pbrMetallicRoughness":{{"baseColorFactor":[1.0,1.0,1.0,1.0],"baseColorTexture":{{"index":0}},"metallicFactor":0.0}}}}],
"textures":[{{"source":0}}],
"images":[{{"bufferView":{png},"mimeType":"image/png"}}],
"accessors":[
  {{"bufferView":{p},"componentType":5126,"count":{count},"type":"VEC3","min":[-0.5,-0.5,-0.5],"max":[0.5,0.5,0.5]}},
  {{"bufferView":{n},"componentType":5126,"count":{count},"type":"VEC3"}},
  {{"bufferView":{i0},"componentType":5125,"count":{},"type":"SCALAR"}},
  {{"bufferView":{i1},"componentType":5125,"count":{},"type":"SCALAR"}},
  {{"bufferView":{t},"componentType":5126,"count":{count},"type":"VEC2"}}],
"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        indices[0].len(),
        indices[1].len(),
        views.join(","),
        bin.len()
    );
    make_glb(json.as_bytes(), &bin)
}

/// A project of its own for each test, removed when it drops.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-gi-scene-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/props")).unwrap();
        std::fs::write(dir.join("content/props/crate.glb"), box_glb()).unwrap();
        Self(dir)
    }

    fn content(&self) -> PathBuf {
        self.0.join("content")
    }

    /// A playtest cook of the project, with the meshes' fields and cards, as one package.
    fn package(&self) -> PathBuf {
        let settings = PipelineSettings {
            local_parallelism: 2,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        let mut cooker = Cooker::with_settings(&self.0, &self.content(), settings).unwrap();
        cooker.add_mesh_processor(Box::new(MeshGiProcessor::load(&self.0).unwrap()));
        let mut db = AssetDb::open(&self.content(), DbSettings::default()).unwrap();
        let report = cooker
            .cook(
                &mut db,
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&self.0.join("cooked")),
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
        report.package.expect("a package")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A headless client on `content`, with SDF GI on under a sun.
fn client(content: ContentSource) -> Client {
    let mut desc = ClientDesc::new("GI scene", "gi-scene");
    desc.width = 64;
    desc.height = 48;
    desc.content = Some(content);
    let client = Client::headless_for_test(desc).unwrap();
    let lighting = &client.features.world().unwrap().lighting;
    lighting.set_settings(LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Sdf,
        surface_cache_lod_bias: 0,
        ..lighting.settings()
    });
    let sun = Vec3::new(0.2, -0.8, -0.5).normalize_or_zero();
    lighting.set_light(1, LightDesc::directional(sun, 20_000.0));
    client
}

fn frames(client: &mut Client, n: usize) {
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 2.0, 4.0)),
        WorldPos::ORIGIN,
        50f32.to_radians(),
    );
    client.features.wait_for_materials();
    for _ in 0..n {
        client.time += 1.0 / 60.0;
        client.render(&camera, None).unwrap();
    }
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

#[test]
fn a_cooked_scene_brings_its_fields_and_cards() {
    if euc_rhi::Device::headless_for_test().is_none() {
        return;
    }
    let project = Project::new("cooked");
    let package = project.package();
    let mut client = client(ContentSource::Package(package));
    let lighting = client.features.world().unwrap().lighting.clone();

    let mut options = SceneOptions::at(WorldPos::ORIGIN);
    options.cast_shadows = false;
    let before = client.renderer.scene().meshes().usage();
    let mut first = client.spawn_scene("props/crate.glb", &options).unwrap();
    assert!(first.skipped.is_empty(), "{:?}", first.skipped);
    assert_eq!(first.nodes.len(), 1);
    let (_, mesh) = first.nodes[0].gi.expect("the crate is a GI mesh");
    // LGT-52: the GI mesh's capture draws the parts the scene uploaded, so the crate is in the
    // mesh pool once: six faces of four vertices and six indices.
    let after = client.renderer.scene().meshes().usage();
    let grew = |k: usize| after[k].0 - before[k].0;
    assert_eq!((grew(0), grew(2)), (24, 36), "{before:?} -> {after:?}");

    // A second spawn shares the GI mesh and adds an instance of its own.
    options.position = at(3.0, 0.0, 0.0);
    let second = client.spawn_scene("props/crate.glb", &options).unwrap();
    let (_, shared) = second.nodes[0].gi.expect("the second crate is a GI mesh");
    assert_eq!(shared, mesh);

    frames(&mut client, 6);
    let stats = lighting.surface_cache_stats();
    assert_eq!((stats.meshes, stats.instances), (1, 2), "{stats:?}");
    assert!(stats.resident_cards >= 12, "{stats:?}");
    // Both parts have a material of their own, so the cards are captured through them.
    let capture = lighting.surface_cache_capture_stats();
    assert_eq!(capture.pending, 0, "{capture:?}");
    assert!(capture.gpu_captures >= 12, "{capture:?}");
    let device = client.renderer.device().clone();
    let attributes = lighting.read_surface_cache_attributes(&device).unwrap();
    let valid: Vec<[u8; 4]> = attributes
        .albedo
        .iter()
        .copied()
        .filter(|a| a[3] == 255)
        .collect();
    let lead = |c: usize| {
        valid
            .iter()
            .filter(|a| (0..3).all(|o| o == c || u16::from(a[c]) > 2 * u16::from(a[o])))
            .count()
    };
    // The textured faces are two thirds of the cards' area, the red ones a third.
    let (red, green) = (lead(0), lead(1));
    assert!(green > valid.len() / 2, "green {green} of {}", valid.len());
    assert!(red > valid.len() / 6, "red {red} of {}", valid.len());

    // Moving the scene moves its GI instance; a non-uniform scale takes it out of the cache,
    // which traces uniform scales only, and a uniform one puts it back.
    first
        .set_transform(
            client.renderer.scene_mut(),
            at(0.0, 0.0, -3.0),
            Quat::IDENTITY,
            Vec3::new(1.0, 2.0, 1.0),
        )
        .unwrap();
    frames(&mut client, 1);
    assert_eq!(lighting.surface_cache_stats().instances, 1);
    first
        .set_transform(
            client.renderer.scene_mut(),
            at(0.0, 0.0, -3.0),
            Quat::IDENTITY,
            Vec3::new(2.0, 2.0, 2.0),
        )
        .unwrap();
    frames(&mut client, 1);
    assert_eq!(lighting.surface_cache_stats().instances, 2);

    // Despawned, a scene's GI instances go with it; the GI mesh stays for the next spawn.
    first.despawn(client.renderer.scene_mut());
    frames(&mut client, 1);
    let stats = lighting.surface_cache_stats();
    assert_eq!((stats.meshes, stats.instances), (1, 1), "{stats:?}");
    second.despawn(client.renderer.scene_mut());
    assert_eq!(
        client.renderer.device().take_validation_errors(),
        Vec::new()
    );
}

#[test]
fn a_content_folder_has_no_gi_meshes() {
    if euc_rhi::Device::headless_for_test().is_none() {
        return;
    }
    let project = Project::new("folder");
    let mut client = client(ContentSource::Folder(project.content()));
    let spawned = client
        .spawn_scene("props/crate.glb", &SceneOptions::at(WorldPos::ORIGIN))
        .unwrap();
    assert!(spawned.skipped.is_empty(), "{:?}", spawned.skipped);
    assert!(spawned.nodes.iter().all(|n| n.gi.is_none()));
    frames(&mut client, 1);
    let lighting = &client.features.world().unwrap().lighting;
    assert_eq!(lighting.surface_cache_stats().meshes, 0);
}

/// The kinds the client reads are the ones the cook writes.
#[test]
fn the_client_reads_the_kinds_the_cook_writes() {
    assert_eq!(euc_client::GI_SDF_KIND, euc_lighting_bake::SDF_KIND);
    assert_eq!(euc_client::GI_CARDS_KIND, euc_lighting_bake::CARDS_KIND);
}
