//! LGT-22: `eucalyptus-cook light bake` on a cooked world written to disk. A second run reads
//! every step from the project's cache and writes the same files; bad input is refused.
//! LGT-37: `--payloads` writes each cell's streamed payloads, the same bytes every run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_lighting::components::{LightCommon, PointLight};
use euc_lighting_bake::{
    generate_lightmap_uvs, LightmapMesh, StaticLight, StaticLighting, UvSettings,
    STATIC_LIGHTING_KIND, WORLD_MANIFEST_FILE,
};
use euc_math::{Quat, Vec3, WorldPos};
use euc_world::{CellId, GridDesc, PayloadRecord, StaticMesh, StaticMeshes, STATIC_MESHES_KIND};
use euc_world_cook::ManifestBuilder;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-light-cmd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cell(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

/// Two 16 m cells, each with a ground tile, one with a lightmapped slab and a lamp.
fn write_world(dir: &Path) {
    let grid = GridDesc::new(16.0, 2, 4, 64.0).unwrap();
    let floor = LightmapMesh::grid([4.0, 4.0], 2);
    let lit = generate_lightmap_uvs(&floor, &UvSettings::default())
        .unwrap()
        .apply(&floor);
    let mesh = |positions: Vec<[f32; 3]>, indices, uv1| {
        encode_cooked_mesh(&MeshIr {
            name: "m".into(),
            normals: positions.iter().map(|_| [0.0, 1.0, 0.0]).collect(),
            positions,
            indices,
            uv1,
            ..MeshIr::default()
        })
        .unwrap()
    };
    let (ground, slab, grey) = (AssetId(0x61), AssetId(0x62), AssetId(0xA1));
    let mut files: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    files.insert(
        ground,
        mesh(
            vec![
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 16.0],
                [16.0, 0.0, 16.0],
                [16.0, 0.0, 0.0],
            ],
            vec![0, 1, 2, 0, 2, 3],
            Vec::new(),
        ),
    );
    files.insert(
        slab,
        mesh(
            lit.positions.clone(),
            lit.indices.clone(),
            lit.uvs.clone().unwrap(),
        ),
    );
    let mut manifest = ManifestBuilder::new(grid);
    let mut next = 0x1000u128;
    let mut add = |manifest: &mut ManifestBuilder, at: CellId, kind, bytes: Vec<u8>| {
        next += 1;
        manifest.add_payload(
            at,
            PayloadRecord {
                kind,
                layer: None,
                asset: AssetId(next),
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        manifest.include_height(at, 0.0, 2.0);
        files.insert(AssetId(next), bytes);
    };
    for x in [8, 9] {
        let c = cell(x);
        let corner = c.bounds(&grid).min;
        let place = |mesh, offset: Vec3| StaticMesh {
            mesh,
            material: grey,
            position: WorldPos(corner.0).offset(offset),
            rotation: Quat::IDENTITY,
            scale: Vec3::new(1.0, 1.0, 1.0),
            flags: 0,
        };
        let mut meshes = vec![place(ground, Vec3::new(0.0, 0.0, 0.0))];
        if x == 8 {
            meshes.push(place(slab, Vec3::new(6.0, 0.01, 6.0)));
            let lamp = StaticLight::point(
                WorldPos(corner.0).offset(Vec3::new(8.0, 1.5, 8.0)),
                &LightCommon::default(),
                &PointLight::default(),
            );
            let lighting = StaticLighting::new(vec![lamp], Vec::new())
                .encode()
                .unwrap();
            add(&mut manifest, c, STATIC_LIGHTING_KIND, lighting);
        }
        let bytes = StaticMeshes { cell: c, meshes }.encode().unwrap();
        add(&mut manifest, c, STATIC_MESHES_KIND, bytes);
    }
    std::fs::write(dir.join(WORLD_MANIFEST_FILE), manifest.finish().unwrap()).unwrap();
    for (id, bytes) in files {
        std::fs::write(dir.join(format!("{:032x}.bin", id.0)), bytes).unwrap();
    }
}

const BAKE: &str = r#"(
    keys: [(
        sun: Some((direction: (0.0, 0.8, 0.6), illuminance: (10.0, 10.0, 10.0))),
        sky_upper: (0.3, 0.4, 0.6),
        sky_lower: (0.05, 0.05, 0.05),
    )],
    materials: { "a1": (albedo: (0.5, 0.5, 0.5)) },
    capture_samples: 1,
)"#;

/// Few rays and texels, so a bake takes a moment.
const QUICK: &str = r#"{
    "r.gi.bake_rays_per_probe": 16,
    "r.gi.bake_margin_m": 2.0,
    "r.gi.lightmap_texels_per_m": 1.0,
}"#;

fn run(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-light"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn listing(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&path).unwrap())
        })
        .collect()
}

#[test]
fn a_second_bake_reads_every_step_from_the_cache() {
    let root = scratch("twice");
    let (project, world) = (root.join("project"), root.join("world"));
    std::fs::create_dir_all(project.join("content")).unwrap();
    std::fs::create_dir_all(project.join("config")).unwrap();
    std::fs::write(project.join("config/lighting-gi.ron"), QUICK).unwrap();
    std::fs::create_dir_all(&world).unwrap();
    write_world(&world);
    let bake = root.join("bake.ron");
    std::fs::write(&bake, BAKE).unwrap();
    let args = |out: &str| {
        vec![
            "bake".to_string(),
            "--world".into(),
            world.display().to_string(),
            "--bake".into(),
            bake.display().to_string(),
            "--project".into(),
            project.display().to_string(),
            "--out".into(),
            root.join(out).display().to_string(),
        ]
    };
    let call = |out: &str| {
        let a = args(out);
        run(&a.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let (ok, first, err) = call("out1");
    assert!(ok, "{first}{err}");
    // Two cells, one probe volume each, and the first cell's lightmap: three steps baked.
    let total = first.lines().last().unwrap();
    assert!(total.contains("2 cells, 3 steps, 0 cached"), "{first}");
    let (ok, second, err) = call("out2");
    assert!(ok, "{second}{err}");
    assert!(
        second
            .lines()
            .last()
            .unwrap()
            .contains("3 steps, 3 cached, 0 baked"),
        "{second}"
    );
    let (a, b) = (listing(&root.join("out1")), listing(&root.join("out2")));
    assert_eq!(a.len(), 3, "{:?}", a.keys());
    assert_eq!(a, b);
    let bits = cell(8).to_bits();
    assert!(a.contains_key(&format!("{bits:016x}.0.lightmap")));

    // One cell by name.
    let mut one = args("out3");
    one.extend(["--cell".to_string(), "0/9/8/0".into()]);
    let (ok, text, err) = run(&one.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(ok, "{text}{err}");
    assert!(
        text.lines()
            .last()
            .unwrap()
            .contains("1 cells, 1 steps, 1 cached"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn payloads_are_written_and_the_same_each_run() {
    let root = scratch("payloads");
    let (project, world) = (root.join("project"), root.join("world"));
    std::fs::create_dir_all(project.join("content")).unwrap();
    std::fs::create_dir_all(project.join("config")).unwrap();
    std::fs::write(project.join("config/lighting-gi.ron"), QUICK).unwrap();
    std::fs::create_dir_all(&world).unwrap();
    write_world(&world);
    let bake = root.join("bake.ron");
    let two_keys = BAKE.replace("    materials:", "    world: \"e0c41157\",\n    materials:");
    let two_keys = two_keys.replacen(
        "keys: [(",
        "keys: [(sun: Some((direction: (0.0, 0.8, -0.6), illuminance: (0.1, 0.1, 0.1))), \
         sky_upper: (0.01, 0.01, 0.02), sky_lower: (0.0, 0.0, 0.0), \
         to_sun: Some((0.0, -0.8, 0.6))), (",
        1,
    );
    std::fs::write(&bake, &two_keys).unwrap();
    let call = |dir: &str| {
        let a = [
            "bake".to_string(),
            "--world".into(),
            world.display().to_string(),
            "--bake".into(),
            bake.display().to_string(),
            "--project".into(),
            project.display().to_string(),
            "--payloads".into(),
            root.join(dir).display().to_string(),
        ];
        run(&a.iter().map(String::as_str).collect::<Vec<_>>())
    };
    let (ok, text, err) = call("p1");
    assert!(ok, "{text}{err}");
    let (ok, text, err) = call("p2");
    assert!(ok, "{text}{err}");
    let (a, b) = (listing(&root.join("p1")), listing(&root.join("p2")));
    assert_eq!(a, b);
    // Two cells: an index and two keys each.
    assert_eq!(a.keys().filter(|k| k.ends_with(".mblc")).count(), 2);
    assert_eq!(a.keys().filter(|k| k.ends_with(".mblk")).count(), 4);
    let world_id = AssetId(0xe0c41157);
    let index = euc_lighting_bake::baked_lighting_asset(world_id, cell(8));
    let bytes = &a[&format!("{:032x}.mblc", index.0)];
    let decoded = euc_lighting::BakedCellLighting::decode(bytes).unwrap();
    assert_eq!(decoded.keys.len(), 2);
    assert!(decoded.keys[0].y < 0.0 && decoded.keys[1].y > 0.0);
    assert_eq!(decoded.receivers.len(), 1);
    assert_eq!(decoded.casters, vec![0]);
    // A night key baked with the moon as its sun is named by the sun's direction; a sunless
    // key needs a direction, and --payloads the world's id.
    let sunless = two_keys.replace(
        "sun: Some((direction: (0.0, 0.8, 0.6)",
        "to_sun: None, sun: Some((direction: (0.0, 0.8, 0.6)",
    );
    let sunless = sunless.replacen(
        "sun: Some((direction: (0.0, 0.8, -0.6), illuminance: (0.1, 0.1, 0.1)))",
        "sun: None",
        1,
    );
    let sunless = sunless.replacen("to_sun: Some((0.0, -0.8, 0.6))", "to_sun: None", 1);
    std::fs::write(&bake, sunless).unwrap();
    let (ok, _, err) = call("p3");
    assert!(!ok && err.contains("no sun"), "{err}");
    std::fs::write(&bake, BAKE).unwrap();
    let (ok, _, err) = call("p4");
    assert!(!ok && err.contains("world"), "{err}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn bad_input_is_refused() {
    let root = scratch("bad");
    let (ok, _, err) = run(&["bake"]);
    assert!(!ok && err.contains("--world"), "{err}");
    let (ok, _, err) = run(&["bake", "--cell", "nine"]);
    assert!(!ok && err.contains("L/X/Y/S"), "{err}");
    let (ok, _, _) = run(&["frobnicate"]);
    assert!(!ok);
    // A world without a manifest, and a bake file that does not parse.
    let bake = root.join("bake.ron");
    std::fs::write(&bake, "(keys: [], nonsense: 1)").unwrap();
    let w = root.display().to_string();
    let b = bake.display().to_string();
    let (ok, _, err) = run(&["bake", "--world", &w, "--bake", &b, "--project", &w]);
    assert!(!ok && err.contains("bake.ron"), "{err}");
    std::fs::write(&bake, BAKE).unwrap();
    let (ok, _, err) = run(&["bake", "--world", &w, "--bake", &b, "--project", &w]);
    assert!(!ok && err.contains(WORLD_MANIFEST_FILE), "{err}");
    let _ = std::fs::remove_dir_all(root);
}
