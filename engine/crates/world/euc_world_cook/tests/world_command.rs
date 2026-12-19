//! WPART-28: `eucalyptus-cook world hlod` cooks a world's HLOD through the project's cook
//! cache, and reports why each proxy it cooks again was cooked.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A scratch project that is removed when the test ends.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-world-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/props")).unwrap();
        std::fs::write(dir.join("content/props/box.obj"), box_obj(1.0)).unwrap();
        std::fs::write(dir.join("content/props/tall.obj"), box_obj(3.0)).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A closed box `height` metres tall, two metres across: generated, no content.
fn box_obj(height: f32) -> String {
    let mut text = String::from("o box\n");
    for (x, y, z) in [
        (-1.0, 0.0, -1.0),
        (1.0, 0.0, -1.0),
        (1.0, 0.0, 1.0),
        (-1.0, 0.0, 1.0),
        (-1.0, 1.0, -1.0),
        (1.0, 1.0, -1.0),
        (1.0, 1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ] {
        text.push_str(&format!("v {x} {} {z}\n", y * height));
    }
    for face in [
        [1, 3, 2],
        [1, 4, 3],
        [5, 6, 7],
        [5, 7, 8],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 4, 8],
        [3, 8, 7],
        [4, 1, 5],
        [4, 5, 8],
    ] {
        text.push_str(&format!("f {} {} {}\n", face[0], face[1], face[2]));
    }
    text
}

/// A world of `count` objects in the leaf cells around (512, 512) of the default grid, the
/// first at `x0` metres along X.
fn world_file(count: u32, x0: f64) -> String {
    let mut objects = String::new();
    for i in 0..count {
        let (cx, cz) = (512 + i % 4, 512 + i / 4);
        let x = if i == 0 {
            x0
        } else {
            f64::from(cx - 512) * 128.0 + 40.0
        };
        let z = f64::from(cz - 512) * 128.0 + 40.0;
        let mesh = if i % 2 == 0 {
            "props/box.obj"
        } else {
            "props/tall.obj"
        };
        objects.push_str(&format!(
            "(guid: {}, cell: (0, {cx}, {cz}, 0), mesh: {mesh:?}, position: ({x:?}, 0.0, {z:?})),\n",
            i + 1
        ));
    }
    format!("(world: \"e0c41157\", objects: [\n{objects}])\n")
}

fn hlod(project: &Project, world: &str) -> Vec<String> {
    let file = project.path().join("world.hlod.ron");
    std::fs::write(&file, world).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
        .arg("hlod")
        .arg("--project")
        .arg(project.path())
        .arg("--world")
        .arg(&file)
        .arg("--out")
        .arg(project.path().join("out"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout.lines().map(str::to_string).collect()
}

#[test]
fn a_world_cooked_twice_is_all_cache_hits_and_an_edit_says_why() {
    let project = Project::new("twice");
    let first = hlod(&project, &world_file(8, 40.0));
    let summary = &first[0];
    assert!(summary.starts_with("world e0c41157 hlod: "), "{first:?}");
    let rebuilt: Vec<&String> = first.iter().filter(|l| l.starts_with("rebuilt ")).collect();
    assert!(!rebuilt.is_empty(), "{first:?}");
    assert!(rebuilt.iter().all(|l| l.ends_with(": new")), "{first:?}");
    assert!(summary.contains("cache 0 hits"), "{first:?}");
    // The proxies were written.
    let written = std::fs::read_dir(project.path().join("out"))
        .unwrap()
        .count();
    assert!(written >= 2, "{written}");

    // Nothing changed: every step from the cache, nothing rebuilt.
    let second = hlod(&project, &world_file(8, 40.0));
    assert_eq!(second.len(), 1, "{second:?}");
    assert!(second[0].contains(" 0 rebuilt"), "{second:?}");
    assert!(!second[0].contains("cache 0 hits"), "{second:?}");

    // One object moved: its proxy for its objects, the ones above it for their child.
    let third = hlod(&project, &world_file(8, 60.0));
    let rebuilt: Vec<&String> = third.iter().filter(|l| l.starts_with("rebuilt ")).collect();
    assert!(
        rebuilt
            .iter()
            .any(|l| l.ends_with(": its objects or settings changed")),
        "{third:?}"
    );
    assert!(
        rebuilt
            .iter()
            .any(|l| l.contains(": child proxies changed:")),
        "{third:?}"
    );
    assert!(!rebuilt.iter().any(|l| l.ends_with(": new")), "{third:?}");

    // The cache cleared under the same world: the same inputs, not cached.
    std::fs::remove_dir_all(project.path().join(".eucalyptus/ddc")).unwrap();
    let fourth = hlod(&project, &world_file(8, 60.0));
    let rebuilt: Vec<&String> = fourth
        .iter()
        .filter(|l| l.starts_with("rebuilt "))
        .collect();
    assert!(!rebuilt.is_empty(), "{fourth:?}");
    assert!(
        rebuilt
            .iter()
            .all(|l| l.ends_with(": same inputs, not in the cache")),
        "{fourth:?}"
    );
}

#[test]
fn a_bad_world_file_fails_the_command_with_a_reason() {
    let project = Project::new("bad");
    let file = project.path().join("world.hlod.ron");
    for (world, why) in [
        ("(world: \"e0c41157\", objects: [(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/none.obj\", position: (0.0, 0.0, 0.0))])", "cooked no mesh"),
        ("(world: \"not hex\", objects: [])", "not a hex asset id"),
        ("(world: \"e0c41157\", objects: [], extra: 1)", "extra"),
    ] {
        std::fs::write(&file, world).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
            .args(["hlod", "--project"])
            .arg(project.path())
            .arg("--world")
            .arg(&file)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(why), "{stderr}");
    }
}

/// A world of `count` base objects as [`world_file`] places them, plus one object in the
/// night layer in each of the first two cells, with flags.
fn layered_world_file(count: u32) -> String {
    let base = world_file(count, 40.0);
    let night = "(guid: 101, cell: (0, 512, 512, 0), mesh: \"props/tall.obj\", layer: Some(3), \
                 position: (70.0, 0.0, 20.0), flags: 1),\n\
                 (guid: 102, cell: (0, 513, 512, 0), mesh: \"props/box.obj\", layer: Some(3), \
                 position: (190.0, 0.0, 20.0), rotation: (0.0, 0.70710677, 0.0, 0.70710677)),\n";
    base.replacen(
        "objects: [\n",
        &format!("layers: [(id: 3, kind: TimeOfDay)], objects: [\n{night}"),
        1,
    )
}

/// Every file of the output folder, by name.
fn outputs(project: &Project) -> std::collections::BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(project.path().join("out"))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect()
}

/// WPART-35: the command writes one `static_meshes` payload per cell and layer with meshes,
/// each listed in the world manifest, every mesh's pivot inside its cell's loose bounds, and
/// a second cook writes the same bytes.
#[test]
fn the_world_command_writes_static_mesh_payloads() {
    use euc_world::{
        CellId, DataLayerId, GridDesc, StaticMeshes, WorldManifest, STATIC_MESHES_KIND,
    };

    let project = Project::new("statics");
    let lines = hlod(&project, &layered_world_file(8));
    // Eight base objects in eight cells, and the night layer in two of them.
    assert!(
        lines[0].ends_with("10 static mesh payloads of 10 meshes"),
        "{lines:?}"
    );
    let first = outputs(&project);
    let grid = GridDesc::default();
    let payloads: Vec<StaticMeshes> = first
        .iter()
        .filter(|(name, _)| name.ends_with(".static_meshes"))
        .map(|(_, bytes)| StaticMeshes::decode(bytes).unwrap())
        .collect();
    assert_eq!(payloads.len(), 10);
    for payload in &payloads {
        assert!(!payload.meshes.is_empty());
        let loose = payload.cell.loose_bounds(&grid);
        for mesh in &payload.meshes {
            assert!(loose.contains_point(mesh.position), "{}", payload.cell);
        }
    }
    let (_, manifest) = first
        .iter()
        .find(|(name, _)| name.ends_with(".manifest"))
        .expect("a manifest");
    let manifest = WorldManifest::open(manifest.clone()).unwrap();
    assert_eq!(manifest.layers().count(), 1);
    let mut listed = Vec::new();
    for cell in manifest.cells() {
        for payload in manifest.payloads(&cell) {
            if payload.kind == STATIC_MESHES_KIND {
                let bytes = &first[&format!("{:032x}.static_meshes", payload.asset.0)];
                assert_eq!(payload.stored_bytes as usize, bytes.len());
                assert_eq!(StaticMeshes::decode(bytes).unwrap().cell, cell.id);
                listed.push((cell.id, payload.layer));
            }
        }
    }
    listed.sort();
    let night = Some(DataLayerId(3));
    let a = CellId::new(0, 512, 512, 0).unwrap();
    let b = CellId::new(0, 513, 512, 0).unwrap();
    assert_eq!(listed.len(), 10);
    assert!(listed.contains(&(a, night)) && listed.contains(&(b, night)));
    assert!(listed.contains(&(a, None)) && listed.contains(&(b, None)));

    // The same world again: every file the same bytes.
    hlod(&project, &layered_world_file(8));
    assert_eq!(outputs(&project), first);
}

#[test]
fn a_static_mesh_outside_its_cell_or_layer_fails_the_command() {
    let project = Project::new("statics-bad");
    let file = project.path().join("world.hlod.ron");
    for (world, why) in [
        (
            "(world: \"e0c41157\", objects: [(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/box.obj\", position: (500.0, 0.0, 0.0))])",
            "outside the loose bounds of its cell",
        ),
        (
            "(world: \"e0c41157\", objects: [(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/box.obj\", layer: Some(9), position: (0.0, 0.0, 0.0))])",
            "data layer 9 is not in the world's layers",
        ),
    ] {
        std::fs::write(&file, world).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
            .args(["hlod", "--project"])
            .arg(project.path())
            .arg("--world")
            .arg(&file)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(why), "{stderr}");
    }
}

/// WPART-16: with atlases on, the command bakes each proxy's atlas from the materials and
/// textures its own cook made, and writes it beside the proxy.
#[test]
fn world_hlod_writes_atlases_from_the_cooks_materials() {
    use euc_world::{HlodAtlas, HlodDesc, WorldManifest, HLOD_ATLAS_KIND};
    use euc_world_cook::{cook_world_hlod, HlodSettings};

    let project = Project::new("atlas");
    // A box painted from its OBJ's material library: generated, no content.
    let painted = format!("mtllib paint.mtl\nusemtl red\n{}", box_obj(2.0));
    std::fs::write(project.path().join("content/props/painted.obj"), painted).unwrap();
    std::fs::write(
        project.path().join("content/props/paint.mtl"),
        "newmtl red\nKd 0.8 0.1 0.05\n",
    )
    .unwrap();
    let world = "(world: \"e0c41157\", objects: [\n\
        (guid: 1, cell: (0, 512, 512, 0), mesh: \"props/painted.obj\", position: (40.0, 0.0, 40.0), \
         materials: [\"props/painted.obj#material/red\"]),\n\
        (guid: 2, cell: (0, 513, 512, 0), mesh: \"props/painted.obj\", position: (170.0, 0.0, 40.0), \
         materials: [\"props/painted.obj#material/red\"]),\n])\n";
    let file = project.path().join("world.hlod.ron");
    std::fs::write(&file, world).unwrap();
    let out = project.path().join("out");
    let settings = HlodSettings {
        atlas_px: 64,
        ..HlodSettings::default()
    };
    let report = cook_world_hlod(
        project.path(),
        &project.path().join("content"),
        &file,
        Some(&out),
        &settings,
    )
    .unwrap();
    assert!(report.proxies > 0);
    let files = outputs(&project);
    let (_, manifest) = files
        .iter()
        .find(|(name, _)| name.ends_with(".manifest"))
        .unwrap();
    let manifest = WorldManifest::open(manifest.clone()).unwrap();
    let mut atlases = 0;
    for cell in manifest.cells() {
        let Some(desc) = manifest
            .payloads(&cell)
            .find(|p| p.kind == euc_world::HLOD_DESC_KIND)
        else {
            continue;
        };
        let desc = HlodDesc::decode(&files[&format!("{:032x}.hlod_desc", desc.asset.0)]).unwrap();
        let atlas = manifest
            .payloads(&cell)
            .find(|p| p.kind == HLOD_ATLAS_KIND)
            .expect("every proxy with a mesh lists its atlas");
        assert_eq!(atlas.asset, desc.atlas);
        assert!(desc.materials.is_empty());
        let bytes = &files[&format!("{:032x}.hlod_atlas", atlas.asset.0)];
        let parsed = HlodAtlas::parse(bytes).unwrap();
        assert_eq!(parsed.px, 64);
        // The paint is in the atlas: its mean colour is the material's red.
        let albedo = euc_asset_pipeline::CookedTexture::decode(parsed.albedo).unwrap();
        let rgba = albedo.level_rgba8(albedo.mips.len() - 1).unwrap();
        assert!(rgba[0] > 150 && rgba[1] < 120 && rgba[2] < 100, "{rgba:?}");
        atlases += 1;
    }
    assert!(atlases >= 2, "{atlases}");
    // Atlases off, the default: no atlas is written.
    let _ = std::fs::remove_dir_all(&out);
    cook_world_hlod(
        project.path(),
        &project.path().join("content"),
        &file,
        Some(&out),
        &HlodSettings::default(),
    )
    .unwrap();
    assert!(!outputs(&project)
        .keys()
        .any(|name| name.ends_with(".hlod_atlas")));
}
