//! LGT-22: `eucalyptus-cook light bake` on a cooked world written to disk. A second run reads
//! every step from the project's cache and writes the same files; bad input is refused.
//! LGT-37: `--payloads` writes each cell's streamed payloads, the same bytes every run.
//! WPART-46: a world's rooms are baked after its cells.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_lighting::components::{LightCommon, PointLight};
use euc_lighting_bake::{
    generate_lightmap_uvs, point_light, LightmapMesh, StaticLighting, UvSettings,
    STATIC_LIGHTING_KIND,
};
use euc_math::{DAabb, Quat, Vec3, WorldPos};
use euc_world::{
    CellId, GridDesc, InteriorId, PayloadRecord, PortalId, PortalKind, PortalRecord, StaticMesh,
    StaticMeshes, STATIC_MESHES_KIND,
};
use euc_world_cook::{manifest_name, InteriorDesc, ManifestBuilder};

const WORLD: AssetId = AssetId(0xe0c4_1157);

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
    write_world_with(dir, false);
}

/// [`write_world`]'s world, with interior 7 in the second cell when `room`: a lightmapped slab
/// under a ceiling.
fn write_world_with(dir: &Path, room: bool) {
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
            let lamp = point_light(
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
    if room {
        let id = InteriorId(7);
        let mut low = WorldPos(cell(9).bounds(&grid).min.0).offset(Vec3::new(9.0, 0.0, 9.0));
        // A cell's own bounds go all the way down.
        low.0.y = 0.0;
        let place = |mesh, offset: Vec3, scale| StaticMesh {
            mesh,
            material: grey,
            position: low.offset(offset),
            rotation: Quat::IDENTITY,
            scale,
            flags: 0,
        };
        // The ground tile is 16 m wide.
        let ceiling = place(ground, Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.25, 1.0, 0.25));
        let floor = place(slab, Vec3::new(0.0, 0.02, 0.0), Vec3::ONE);
        let bytes = StaticMeshes {
            cell: cell(9),
            meshes: vec![ceiling, floor],
        }
        .encode()
        .unwrap();
        let asset = AssetId(0x2000);
        manifest.add_interior(InteriorDesc {
            id,
            bounds: DAabb {
                min: low,
                max: low.offset(Vec3::new(4.0, 3.0, 4.0)),
            },
        });
        manifest.add_portal(PortalRecord {
            id: PortalId(1),
            from: id,
            to: None,
            kind: PortalKind::Door,
            flags: 0,
            door: None,
            centre: low.offset(Vec3::new(2.0, 1.0, 0.0)),
            normal: [0.0, 0.0, -1.0],
            half_extents: [0.5, 1.0],
        });
        manifest.add_interior_payload(
            id,
            PayloadRecord {
                kind: STATIC_MESHES_KIND,
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        files.insert(asset, bytes);
    }
    std::fs::write(dir.join(manifest_name(WORLD)), manifest.finish().unwrap()).unwrap();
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
    // key needs a direction. The bake file need not name the world.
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
    std::fs::write(&bake, two_keys.replace("    world: \"e0c41157\",\n", "")).unwrap();
    let (ok, text, err) = call("p4");
    assert!(ok, "{text}{err}");
    assert_eq!(listing(&root.join("p4")), a);
    let _ = std::fs::remove_dir_all(root);
}

/// WPART-46: a room's lightmap is baked after the cells, or with a cell it is over, and its
/// payloads are written beside theirs.
#[test]
fn a_room_is_baked_with_its_cells() {
    let root = scratch("room");
    let (project, world) = (root.join("project"), root.join("world"));
    std::fs::create_dir_all(project.join("content")).unwrap();
    std::fs::create_dir_all(project.join("config")).unwrap();
    std::fs::write(project.join("config/lighting-gi.ron"), QUICK).unwrap();
    std::fs::create_dir_all(&world).unwrap();
    write_world_with(&world, true);
    let bake = root.join("bake.ron");
    let named = BAKE.replace("    materials:", "    world: \"e0c41157\",\n    materials:");
    std::fs::write(&bake, named).unwrap();
    let call = |out: &str, more: &[&str]| {
        let mut a = vec![
            "bake".to_string(),
            "--world".into(),
            world.display().to_string(),
            "--bake".into(),
            bake.display().to_string(),
            "--project".into(),
            project.display().to_string(),
            "--out".into(),
            root.join(out).display().to_string(),
            "--payloads".into(),
            root.join(format!("{out}-payloads")).display().to_string(),
        ];
        a.extend(more.iter().map(|s| s.to_string()));
        let (ok, text, err) = run(&a.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(ok, "{text}{err}");
        (text, listing(&root.join(out)))
    };
    // Two cells' probes, the first cell's lightmap, and the room's probes and lightmap.
    let (text, first) = call("out1", &[]);
    assert!(
        text.contains("interior 7: 1 probe volumes, 1 lightmaps; 0 of 2 steps cached"),
        "{text}"
    );
    let total = text.lines().last().unwrap();
    assert!(
        total.contains("2 cells, 1 interiors, 5 steps, 0 cached"),
        "{text}"
    );
    assert!(first.contains_key("interior-7.0.lightmap"));
    let probes = euc_lighting::ProbeVolume::from_bytes(&first["interior-7.0.probes"]).unwrap();
    let payloads = listing(&root.join("out1-payloads"));
    let id = AssetId(0xe0c41157);
    let index = euc_lighting_bake::interior_baked_lighting_asset(id, InteriorId(7));
    let bytes = &payloads[&format!("{:032x}.mblc", index.0)];
    let index = euc_lighting::BakedCellLighting::decode(bytes).unwrap();
    let grid = euc_lighting::BakedProbeGrid::of(&probes);
    assert_eq!(index.probes, Some(grid));
    assert_eq!((index.receivers[0].instance, index.casters), (1, vec![0]));
    let key = euc_lighting_bake::interior_baked_lighting_key_asset(id, InteriorId(7), 0);
    assert!(payloads.contains_key(&format!("{:032x}.mblk", key.0)));

    let (text, second) = call("out2", &[]);
    let total = text.lines().last().unwrap();
    assert!(total.contains("5 steps, 5 cached, 0 baked"), "{text}");
    assert_eq!(first, second);
    assert_eq!(payloads, listing(&root.join("out2-payloads")));

    // With the cell the room is over, and not with the other.
    let (text, with) = call("out3", &["--cell", "0/9/8/0"]);
    assert!(text.contains("1 cells, 1 interiors, 3 steps"), "{text}");
    assert!(with.contains_key("interior-7.0.lightmap"));
    let (text, without) = call("out4", &["--cell", "0/8/8/0"]);
    assert!(!text.contains("interior"), "{text}");
    assert!(!without.contains_key("interior-7.0.lightmap"));
    let _ = std::fs::remove_dir_all(root);
}

/// LGT-71: an OBJ without a second UV set whose `.meta` asks for lightmap UVs has a lightmap after
/// the two commands, with no other step, and its rect is no smaller than half of what its UVs were
/// laid out for. Without the setting the command says which setting is missing.
#[test]
fn a_source_that_asks_for_lightmap_uvs_has_a_lightmap() {
    use euc_reflect::settings::SettingValue;
    let root = scratch("uvs");
    let content = root.join("content");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/lighting-gi.ron"), QUICK).unwrap();
    let mut obj = String::from("o block\n");
    for k in 0..8 {
        let [x, y, z] = [0, 1, 2].map(|a| k >> a & 1);
        obj.push_str(&format!("v {x} {y} {z}\n"));
    }
    for face in [
        "1 3 4 2", "5 6 8 7", "1 2 6 5", "3 7 8 4", "1 5 7 3", "2 4 8 6",
    ] {
        obj.push_str(&format!("f {face}\n"));
    }
    std::fs::write(content.join("block.obj"), obj).unwrap();
    let low = cell(8)
        .bounds(&GridDesc::new(16.0, 3, 5, 64.0).unwrap())
        .min
        .0;
    let object = |guid: u32, x: f64, y: f64| {
        format!(
            "(guid: {guid}, cell: (0, 8, 8, 0), mesh: \"block.obj\", \
             position: ({:?}, {y:?}, {:?}), scale: (2.0, 1.0, 2.0))",
            low.x + x,
            low.z + 6.0
        )
    };
    let world = format!(
        "(world: \"{:x}\", grid: (leaf_size_m: 16.0, levels: 3, size_log2: 5, \
         slab_height_m: 64.0), objects: [{}, {}])",
        WORLD.0,
        object(1, 3.0, 0.0),
        object(2, 8.0, 0.0),
    );
    std::fs::write(root.join("world.ron"), world).unwrap();
    std::fs::write(root.join("bake.ron"), BAKE).unwrap();
    let meta = |texels_per_m: Option<i64>| {
        let (_, name, version) = euc_asset_pipeline::importer_for("block.obj").unwrap();
        let mut importer = euc_asset_db::ImporterMeta {
            name: name.into(),
            version,
            ..Default::default()
        };
        if let Some(n) = texels_per_m {
            let value = SettingValue::Int(n);
            importer.settings.insert("lightmap_uvs".into(), value);
        }
        euc_asset_db::MetaFile::new(AssetId(0x71), euc_asset_db::types::SCENE, importer)
            .write(&content.join("block.obj.meta"))
            .unwrap();
    };
    let call = |out: &str| {
        let cooked = root.join("cooked");
        euc_world_cook::cook_world_hlod(
            &root,
            &content,
            &root.join("world.ron"),
            Some(&cooked),
            &euc_world_cook::HlodSettings::default(),
        )
        .unwrap();
        let path = |p: PathBuf| p.display().to_string();
        let (world, bake) = (path(cooked), path(root.join("bake.ron")));
        let (project, out_dir) = (path(root.clone()), path(root.join(out)));
        let (ok, text, err) = run(&[
            "bake",
            "--world",
            &world,
            "--bake",
            &bake,
            "--project",
            &project,
            "--out",
            &out_dir,
        ]);
        assert!(ok, "{text}{err}");
        (text, listing(&root.join(out)))
    };
    meta(Some(64));
    let (text, first) = call("out1");
    assert!(text.contains("lightmap: 2 objects, "), "{text}");
    assert!(!text.contains("lightmap_uvs"), "{text}");
    let bits = cell(8).to_bits();
    let map = &first[&format!("{bits:016x}.0.lightmap")];
    let map = euc_lighting::Lightmap::decode(map).unwrap();
    assert_eq!(map.rects.len(), 2);
    // The bake's own density, a texel a metre, asks for a few; the layout's side holds it up.
    let (source, asset) = (AssetId(0x71), "mesh/block");
    let mesh = listing(&root.join("cooked"))
        .into_iter()
        .find(|(name, _)| name.starts_with(&format!("{:032x}", AssetId::derive(source, asset).0)))
        .expect("the mesh in the world's folder")
        .1;
    let laid_out = euc_asset_pipeline::decode_cooked_mesh(&mesh).unwrap();
    assert!(laid_out.lightmap_resolution >= 64);
    for [_, _, side] in &map.rects {
        assert!(2 * side >= laid_out.lightmap_resolution, "{side}");
    }
    let (text, second) = call("out2");
    let total = text.lines().last().unwrap();
    assert!(total.contains(", 0 baked"), "{text}");
    assert_eq!(first, second);

    meta(None);
    let (text, bare) = call("out3");
    assert!(text.contains("`lightmap_uvs: true`"), "{text}");
    assert!(!bare.keys().any(|k| k.ends_with(".lightmap")));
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
    assert!(!ok && err.contains("no world manifest in"), "{err}");
    // `--list` writes into the world, `--payloads` elsewhere.
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-light"))
        .args([
            "bake",
            "--world",
            &w,
            "--bake",
            &b,
            "--list",
            "--payloads",
            &w,
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&out.stderr).contains("exclude each other"));
    let _ = std::fs::remove_dir_all(root);
}

/// LGT-35: `light_bake`, through `euc_lighting`'s surface and a registry as the engine server
/// serves it.
#[cfg(feature = "tools")]
mod light_bake_tool {
    use super::*;
    use std::sync::Arc;

    use euc_agent_surface::session::{SessionAccess, SessionMut};
    use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
    use euc_lighting::LightSurface;
    use euc_lighting_bake::{BakeQuality, CellBakeSettings, ProjectBaker};
    use serde_json::{json, Value};

    struct NoSessions;

    impl SessionAccess for NoSessions {
        fn ids(&self) -> Vec<String> {
            Vec::new()
        }
        fn with_session_dyn(
            &self,
            id: &str,
            _: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
        ) -> Result<(), ToolError> {
            Err(ToolError::not_found(format!("session `{id}`"), "none open"))
        }
    }

    /// A project holding a cooked world under `cooked/world` and its bake file.
    fn project(root: &Path, name: &str) -> PathBuf {
        let project = root.join(name);
        std::fs::create_dir_all(project.join("content")).unwrap();
        std::fs::create_dir_all(project.join("config")).unwrap();
        std::fs::create_dir_all(project.join("cooked/world")).unwrap();
        std::fs::write(project.join("config/lighting-gi.ron"), QUICK).unwrap();
        write_world(&project.join("cooked/world"));
        std::fs::write(project.join("bake.ron"), BAKE).unwrap();
        project
    }

    fn registry(project: &Path, grants: Grants) -> Registry {
        let mut reg = Registry::new(grants);
        reg.register(
            LightSurface::new(Arc::new(NoSessions))
                .with_baker(Arc::new(ProjectBaker::new(project))),
        )
        .unwrap();
        reg
    }

    fn bake(reg: &mut Registry, args: Value) -> Result<Value, ToolError> {
        reg.call("light_bake", &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn one_cell_gives_the_bytes_the_command_gives() {
        let root = scratch("tool-gate");
        // The command bakes in one project, the tool in another: two caches, so neither run
        // reads the other's results.
        let by_command = project(&root, "command");
        let by_tool = project(&root, "tool");
        let out = root.join("command-out");
        let (ok, text, err) = run(&[
            "bake",
            "--world",
            &by_command.join("cooked/world").display().to_string(),
            "--bake",
            &by_command.join("bake.ron").display().to_string(),
            "--project",
            &by_command.display().to_string(),
            "--cell",
            "0/8/8/0",
            "--out",
            &out.display().to_string(),
        ]);
        assert!(ok, "{text}{err}");

        let mut reg = registry(&by_tool, Grants::all());
        let args = json!({ "world": "cooked/world", "bake": "bake.ron", "cells": ["0/8/8/0"], "out": "baked" });
        let first = bake(&mut reg, args.clone()).unwrap();
        assert_eq!(first["quality"], "project");
        assert_eq!(first["cells"][0]["cell"], "0/8/8/0");
        // A probe volume and the slab's lightmap, both baked now.
        assert_eq!(first["steps"], 2, "{first}");
        assert_eq!(first["cache_hits"], 0, "{first}");
        assert_eq!(first["cells"][0]["lightmaps"], 1);
        let (command, tool) = (listing(&out), listing(&by_tool.join("baked")));
        assert_eq!(command.len(), 2, "{:?}", command.keys());
        assert_eq!(command, tool, "the tool writes the command's bytes");

        // Again: every step from the project's cache, the same bytes.
        let second = bake(&mut reg, args).unwrap();
        assert_eq!(second["cache_hits"], 2, "{second}");
        assert_eq!(listing(&by_tool.join("baked")), command);
        let _ = std::fs::remove_dir_all(root);
    }

    /// WPART-46: the tool bakes a cell's room, writes the command's bytes and lists it.
    #[test]
    fn a_room_is_listed_beside_its_cells() {
        let root = scratch("tool-room");
        let (by_command, by_tool) = (project(&root, "command"), project(&root, "tool"));
        for p in [&by_command, &by_tool] {
            write_world_with(&p.join("cooked/world"), true);
        }
        let out = root.join("command-out");
        let (ok, text, err) = run(&[
            "bake",
            "--world",
            &by_command.join("cooked/world").display().to_string(),
            "--bake",
            &by_command.join("bake.ron").display().to_string(),
            "--project",
            &by_command.display().to_string(),
            "--out",
            &out.display().to_string(),
        ]);
        assert!(ok, "{text}{err}");
        let mut reg = registry(&by_tool, Grants::all());
        let mut args = json!({ "world": "cooked/world", "bake": "bake.ron", "out": "baked" });
        let all = bake(&mut reg, args.clone()).unwrap();
        assert_eq!(all["interiors"][0]["interior"], 7, "{all}");
        assert_eq!(all["interiors"][0]["lightmaps"], 1);
        assert_eq!(all["interiors"][0]["probe_volumes"], 1);
        assert_eq!((&all["steps"], &all["cache_hits"]), (&json!(5), &json!(0)));
        assert_eq!(listing(&out), listing(&by_tool.join("baked")));
        // No room over this cell, so none is listed.
        args["cells"] = json!(["0/8/8/0"]);
        let one = bake(&mut reg, args).unwrap();
        assert!(one.get("interiors").is_none(), "{one}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// LGT-66: `list` changes the world folder as `--list` does.
    #[test]
    fn the_tool_lists_as_the_command_does() {
        let root = scratch("tool-list");
        let (by_command, by_tool) = (project(&root, "command"), project(&root, "tool"));
        for p in [&by_command, &by_tool] {
            write_world_with(&p.join("cooked/world"), true);
        }
        let (ok, text, err) = run(&[
            "bake",
            "--world",
            &by_command.join("cooked/world").display().to_string(),
            "--list",
            "--bake",
            &by_command.join("bake.ron").display().to_string(),
            "--project",
            &by_command.display().to_string(),
        ]);
        assert!(ok, "{text}{err}");
        // Two cells' indexes and keys, and the room's.
        assert!(
            text.contains(
                "listed 6 payloads in the world's manifest, removed 0 files\nlight bake:"
            ),
            "{text}"
        );
        let mut reg = registry(&by_tool, Grants::all());
        let mut args = json!({ "world": "cooked/world", "bake": "bake.ron", "list": true });
        let before = listing(&by_tool.join("cooked/world"));
        let done = bake(&mut reg, args.clone()).unwrap();
        assert_eq!((&done["listed"], &done["removed"]), (&json!(6), &json!(0)));
        let after = listing(&by_tool.join("cooked/world"));
        assert_eq!(after.len(), before.len() + 6);
        assert_eq!(after, listing(&by_command.join("cooked/world")));

        args["payloads"] = json!("elsewhere");
        let err = bake(&mut reg, args.clone()).unwrap_err().to_string();
        assert!(err.contains("/list"), "{err}");
        assert!(!by_tool.join("elsewhere").exists());
        // Without `list` nothing is said of it.
        args["list"] = json!(false);
        let plain = bake(&mut reg, args).unwrap();
        assert!(plain.get("listed").is_none() && plain.get("removed").is_none());
        assert_eq!(listing(&by_tool.join("elsewhere")).len(), 6);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_quality_preset_sets_rays_and_samples() {
        let mut settings = CellBakeSettings::new(Vec::new());
        settings.rays_per_probe = 16;
        let mut kept = settings.clone();
        BakeQuality::Project.apply(&mut kept);
        assert_eq!(kept.rays_per_probe, 16);
        BakeQuality::Preview.apply(&mut settings);
        assert_eq!(settings.rays_per_probe, 128);
        assert_eq!(settings.lightmap.as_ref().unwrap().samples_per_texel, 16);
        assert_eq!(settings.capture_samples, 8);
        // A bake without captures keeps none.
        settings.capture_samples = 0;
        BakeQuality::High.apply(&mut settings);
        assert_eq!(
            (settings.rays_per_probe, settings.capture_samples),
            (4096, 0)
        );
        for q in BakeQuality::ALL {
            assert_eq!(BakeQuality::parse(q.as_str()), Some(q));
        }

        let root = scratch("tool-quality");
        let project = project(&root, "p");
        let mut reg = registry(&project, Grants::all());
        let base = json!({ "world": "cooked/world", "bake": "bake.ron", "cells": ["0/9/8/0"] });
        let mut preview = base.clone();
        preview["quality"] = json!("preview");
        preview["out"] = json!("preview");
        let mut plain = base;
        plain["out"] = json!("plain");
        let a = bake(&mut reg, preview).unwrap();
        assert_eq!(a["quality"], "preview");
        bake(&mut reg, plain).unwrap();
        let (a, b) = (
            listing(&project.join("preview")),
            listing(&project.join("plain")),
        );
        assert_eq!(a.len(), 1);
        assert_ne!(
            a, b,
            "128 rays a probe trace other paths than the project's 16"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn light_bake_needs_asset_write_and_stays_in_the_project() {
        let root = scratch("tool-refuse");
        let project = project(&root, "p");
        let mut reader = registry(
            &project,
            Grants::only([Permission::WorldRead, Permission::AssetRead]),
        );
        let args = json!({ "world": "cooked/world", "bake": "bake.ron", "cells": ["0/9/8/0"] });
        assert!(bake(&mut reader, args).is_err());
        let mut reg = registry(&project, Grants::all());
        for (args, needle) in [
            (
                json!({ "world": "../p/cooked/world", "bake": "bake.ron" }),
                "/world",
            ),
            (
                json!({ "world": "cooked/world", "bake": "../bake.ron" }),
                "/bake",
            ),
            (
                json!({ "world": "cooked/none", "bake": "bake.ron" }),
                "cooked/none",
            ),
            (
                json!({ "world": "cooked/world", "bake": "none.ron" }),
                "none.ron",
            ),
            (
                json!({ "world": "cooked/world", "bake": "bake.ron", "out": "../x" }),
                "/out",
            ),
            (
                json!({ "world": "cooked/world", "bake": "bake.ron", "quality": "ultra" }),
                "quality",
            ),
            (
                json!({ "world": "cooked/world", "bake": "bake.ron", "cells": ["nine"] }),
                "cells",
            ),
        ] {
            let err = bake(&mut reg, args).unwrap_err().to_string();
            assert!(err.contains(needle), "{needle}: {err}");
        }
        // Without a baker, no `light_bake`.
        use euc_agent_surface::AgentSurface;
        let plain = LightSurface::new(Arc::new(NoSessions));
        assert!(plain.tools().iter().all(|t| t.name != "light_bake"));
        let _ = std::fs::remove_dir_all(root);
    }
}
