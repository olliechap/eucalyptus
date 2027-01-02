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
        let project = Self(dir);
        // Small atlases: these tests look at no picture, and a side of 512 takes seconds each.
        project.settings(Some(64));
        project
    }

    /// Saves the project's `world.hlod_atlas_px`, or no settings at all.
    fn settings(&self, atlas_px: Option<u16>) {
        let path = self.0.join("config/world-partition.ron");
        let _ = std::fs::remove_file(&path);
        if let Some(px) = atlas_px {
            std::fs::create_dir_all(self.0.join("config")).unwrap();
            std::fs::write(path, format!("{{ \"world.hlod_atlas_px\": {px} }}\n")).unwrap();
        }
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
    // Atlases off, as `HlodSettings::default()` has them: no atlas is written.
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

/// WPART-45: the command reads the project's `world.hlod_*` settings, and bakes atlases unless
/// they say not to.
#[test]
fn the_command_bakes_atlases_at_the_projects_setting() {
    use euc_world::HlodDesc;

    let project = Project::new("setting");
    // One box under one proxy.
    let world = "(world: \"e0c41157\", grid: (levels: 2, size_log2: 1), objects: [(guid: 1, \
                 cell: (0, 1, 1, 0), mesh: \"props/box.obj\", position: (40.0, 0.0, 40.0))])";
    let side = |project: &Project| -> Vec<u16> {
        let _ = std::fs::remove_dir_all(project.path().join("out"));
        hlod(project, world);
        let mut sides: Vec<u16> = outputs(project)
            .iter()
            .filter(|(name, _)| name.ends_with(".hlod_desc"))
            .map(|(_, bytes)| HlodDesc::decode(bytes).unwrap())
            .filter(|desc| desc.triangle_count > 0)
            .map(|desc| desc.atlas_px)
            .collect();
        sides.dedup();
        sides
    };
    // No settings file: the default.
    project.settings(None);
    assert_eq!(side(&project), [512]);
    for px in [64, 0] {
        project.settings(Some(px));
        assert_eq!(side(&project), [px]);
    }
    // Nine boxes are 54 charts, and 64 texels hold 49 with 4 texels round each: the report says
    // so, also when every proxy comes from the cache.
    project.settings(Some(64));
    let boxes: Vec<String> = (0..9)
        .map(|i| {
            let (x, z) = (20.0 + 20.0 * f64::from(i % 3), 20.0 + 20.0 * f64::from(i / 3));
            format!(
                "(guid: {}, cell: (0, 1, 1, 0), mesh: \"props/box.obj\", position: ({x:?}, 0.0, {z:?}))",
                i + 1
            )
        })
        .collect();
    let crowd = format!(
        "(world: \"e0c41157\", grid: (levels: 2, size_log2: 1), objects: [{}])",
        boxes.join(", ")
    );
    for _ in 0..2 {
        let lines = hlod(&project, &crowd);
        let crowded = "crowded atlases: 1 with thinner padding, 0 with a larger side";
        assert!(lines.iter().any(|l| l.starts_with(crowded)), "{lines:?}");
    }
    project.settings(Some(300));
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
        .args(["hlod", "--project"])
        .arg(project.path())
        .arg("--world")
        .arg(project.path().join("world.hlod.ron"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("a power of two from 64 to 4096"),
        "{stderr}"
    );
}

#[test]
fn the_cook_defaults_are_the_settings_files() {
    use euc_reflect::settings::{ModuleSettings, SettingValue, Values};
    use euc_world_cook::HlodSettings;

    let file =
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron");
    let module = ModuleSettings::from_ron(file).unwrap();
    let mut declared = Values::new();
    for key in [
        "world.hlod_max_triangles",
        "world.hlod_max_error",
        "world.hlod_min_size_ratio",
        "world.hlod_impostor_level",
        "world.hlod_atlas_px",
    ] {
        let setting = module.settings.iter().find(|s| s.key == key).unwrap();
        assert!(setting.live, "{key}");
        declared.set(key, setting.default.clone());
    }
    let unset = HlodSettings::from_values(&Values::new());
    assert_eq!(HlodSettings::from_values(&declared), unset);
    // The library's own default is the same with no atlas.
    let none = HlodSettings {
        atlas_px: 0,
        ..unset
    };
    assert_eq!(HlodSettings::default(), none);
    // A value outside its range is one that is not set.
    let mut wrong = Values::new();
    wrong.set("world.hlod_max_triangles", SettingValue::Int(3));
    wrong.set("world.hlod_max_error", SettingValue::Float(f64::NAN));
    wrong.set("world.hlod_impostor_level", SettingValue::Int(300));
    wrong.set("world.hlod_atlas_px", SettingValue::Int(-1));
    assert_eq!(HlodSettings::from_values(&wrong), unset);
}

// ----- interiors and portals (WPART-41) -----

const INTERIORS: [&str; 2] = [
    "(id: 1, bounds: ((10.0, 0.0, 10.0), (18.0, 3.0, 16.0)))",
    "(id: 2, bounds: ((18.0, 0.0, 10.0), (26.0, 3.0, 16.0)))",
];
const PORTALS: [&str; 2] = [
    "(id: 1, from: 1, to: None, kind: Door, starts_open: false, starts_sealed: false, \
     door: Some(77), centre: (14.0, 1.1, 10.0), normal: (0.0, 0.0, -1.0), \
     half_extents: (0.5, 1.1))",
    "(id: 2, from: 1, to: Some(2), kind: Opening, starts_sealed: true, \
     centre: (18.0, 1.1, 13.0), normal: (1.0, 0.0, 0.0), half_extents: (0.5, 1.1))",
];
const EXTERIOR: [&str; 3] = [
    "(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/box.obj\", position: (40.0, 0.0, 40.0))",
    "(guid: 2, cell: (0, 513, 512, 0), mesh: \"props/tall.obj\", position: (170.0, 0.0, 40.0))",
    "(guid: 3, cell: (0, 512, 512, 0), mesh: \"props/tall.obj\", layer: Some(3), \
     position: (70.0, 0.0, 20.0))",
];
const INSIDE: [&str; 3] = [
    "(guid: 11, interior: Some(1), mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))",
    "(guid: 10, interior: Some(1), mesh: \"props/tall.obj\", position: (16.0, 0.5, 14.0), \
     flags: 0)",
    "(guid: 12, interior: Some(2), mesh: \"props/box.obj\", position: (22.0, 0.0, 13.0))",
];

/// A world file with the night layer and these lists.
fn rooms_file(interiors: &[&str], portals: &[&str], objects: &[&str]) -> String {
    let list = |name: &str, items: &[&str]| match items {
        [] => String::new(),
        _ => format!("{name}: [{}], ", items.join(", ")),
    };
    format!(
        "(world: \"e0c41157\", layers: [(id: 3, kind: TimeOfDay)], {}{}objects: [{}])",
        list("interiors", interiors),
        list("portals", portals),
        objects.join(", ")
    )
}

/// The world of the lists above.
fn rooms() -> String {
    rooms_file(&INTERIORS, &PORTALS, &[&EXTERIOR[..], &INSIDE].concat())
}

/// Cooks `world` with `--out` through the library, and returns the report and every file of
/// the output folder, which held nothing before.
fn cook(
    project: &Project,
    world: &str,
) -> Result<
    (
        euc_world_cook::WorldHlodReport,
        std::collections::BTreeMap<String, Vec<u8>>,
    ),
    String,
> {
    let file = project.path().join("world.hlod.ron");
    std::fs::write(&file, world).unwrap();
    let out = project.path().join("out");
    let _ = std::fs::remove_dir_all(&out);
    let report = euc_world_cook::cook_world_hlod(
        project.path(),
        &project.path().join("content"),
        &file,
        Some(&out),
        &euc_world_cook::HlodSettings::default(),
    )?;
    Ok((report, outputs(project)))
}

fn manifest_of(files: &std::collections::BTreeMap<String, Vec<u8>>) -> &Vec<u8> {
    files
        .iter()
        .find(|(name, _)| name.ends_with(".manifest"))
        .expect("a manifest")
        .1
}

#[test]
fn a_world_files_interiors_and_portals_are_cooked() {
    use euc_world::{
        CellId, InteriorId, PortalId, PortalKind, StaticMeshes, WorldManifest,
        PORTAL_STARTS_SEALED, STATIC_MESHES_KIND,
    };
    use euc_world_cook::interior_static_meshes_asset_id;

    let project = Project::new("rooms");
    let lines = hlod(&project, &rooms());
    // The counts of the first line stay the exterior's: two cells' base sets and one layer's.
    assert!(
        lines[0].ends_with("3 static mesh payloads of 3 meshes"),
        "{lines:?}"
    );
    assert_eq!(
        lines[1], "2 interiors, 2 portals, 3 interior static meshes",
        "{lines:?}"
    );
    let files = outputs(&project);
    let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
    let host = CellId::new(0, 512, 512, 0).unwrap();
    let world = euc_asset_db::AssetId(0xe0c4_1157);
    for (id, meshes) in [(1, 2), (2, 1)] {
        let interior = manifest.find_interior(InteriorId(id)).unwrap();
        assert_eq!(interior.host, host);
        let payloads: Vec<_> = manifest.interior_payloads(&interior).collect();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].kind, STATIC_MESHES_KIND);
        assert_eq!(payloads[0].layer, None);
        assert_eq!(
            payloads[0].asset,
            interior_static_meshes_asset_id(world, InteriorId(id))
        );
        let bytes = &files[&format!("{:032x}.static_meshes", payloads[0].asset.0)];
        assert_eq!(payloads[0].stored_bytes as usize, bytes.len());
        let cooked = StaticMeshes::decode(bytes).unwrap();
        assert_eq!(cooked.cell, host, "the header names the host");
        assert_eq!(cooked.meshes.len(), meshes);
        // Every mesh it names is a dependency of the interior.
        let deps: Vec<_> = manifest.interior_dependencies(&interior).collect();
        assert_eq!(deps.len(), meshes);
        assert!(cooked.meshes.iter().all(|m| deps.contains(&m.mesh)));
        if id == 1 {
            // Guid 10, listed after 11, comes first.
            assert_eq!(cooked.meshes[0].position.0.x, 16.0);
            // It says that it casts no shadow; what says nothing casts one (WPART-51).
            let flags: Vec<u32> = cooked.meshes.iter().map(|m| m.flags).collect();
            assert_eq!(flags, [0, 1]);
        }
    }
    let door = manifest.find_portal(PortalId(1)).unwrap();
    assert_eq!((door.from, door.to), (InteriorId(1), None));
    assert_eq!((door.kind, door.flags), (PortalKind::Door, 0));
    assert_eq!(door.door.map(|d| d.0), Some(77));
    assert_eq!(
        [door.centre.0.x, door.centre.0.y, door.centre.0.z],
        [14.0, 1.1, 10.0]
    );
    assert_eq!(
        (door.normal, door.half_extents),
        ([0.0, 0.0, -1.0], [0.5, 1.1])
    );
    let inner = manifest.find_portal(PortalId(2)).unwrap();
    assert_eq!((inner.from, inner.to), (InteriorId(1), Some(InteriorId(2))));
    assert_eq!(
        (inner.kind, inner.flags, inner.door),
        (PortalKind::Opening, PORTAL_STARTS_SEALED, None)
    );

    // The rooms and portals read back into a builder too (TERR-43).
    assert_eq!(
        euc_world_cook::ManifestBuilder::from_manifest(&manifest)
            .finish()
            .unwrap(),
        *manifest_of(&files)
    );

    // An interior with no meshes has no payload, and is valid.
    let (report, files) = cook(
        &project,
        &rooms_file(&INTERIORS, &PORTALS, &[EXTERIOR[0], INSIDE[2]]),
    )
    .unwrap();
    assert_eq!((report.interiors, report.interior_static_meshes), (2, 1));
    let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
    let empty = manifest.find_interior(InteriorId(1)).unwrap();
    assert_eq!(manifest.interior_payloads(&empty).count(), 0);
}

#[test]
fn a_world_with_rooms_cooks_to_the_same_bytes_in_any_order() {
    let project = Project::new("rooms-order");
    let (_, first) = cook(&project, &rooms()).unwrap();
    let (_, second) = cook(&project, &rooms()).unwrap();
    assert!(second == first, "the same file twice");
    let reversed = |items: &[&'static str]| items.iter().rev().copied().collect::<Vec<_>>();
    let objects = reversed(&[&EXTERIOR[..], &INSIDE].concat());
    let (_, other) = cook(
        &project,
        &rooms_file(&reversed(&INTERIORS), &reversed(&PORTALS), &objects),
    )
    .unwrap();
    assert!(other == first, "the same lists reversed");
}

/// A file with no interiors gives the manifest `ManifestBuilder` gives when it is handed the
/// layers, the proxies and the static meshes alone.
#[test]
fn a_world_without_rooms_keeps_its_manifest() {
    use euc_asset_db::{types, AssetDb, AssetId, DbSettings};
    use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
    use euc_math::{DVec3, Quat, Vec3, WorldPos};
    use euc_world::{CellId, DataLayerId, DataLayerKind, GridDesc, ManifestLayer};
    use euc_world_cook::{
        build_hlod, build_static_meshes, HlodSettings, HlodSource, ManifestBuilder,
        NoHlodMaterials, StaticMeshObject,
    };

    let project = Project::new("no-rooms");
    let (report, files) = cook(&project, &rooms_file(&[], &[], &EXTERIOR)).unwrap();
    assert_eq!((report.interiors, report.portals), (0, 0));
    assert!(!report.lines().iter().any(|line| line.contains("interior")));

    let content = project.path().join("content");
    let mut db = AssetDb::open(&content, DbSettings::load(project.path()).unwrap()).unwrap();
    let cooked = Cooker::new(project.path(), &content)
        .unwrap()
        .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
        .unwrap();
    let mesh = |path: &str| {
        cooked
            .sources
            .iter()
            .filter(|source| source.path == path)
            .flat_map(|source| &source.artifacts)
            .find(|artifact| artifact.type_id == types::MESH)
            .unwrap()
    };
    let (small, tall) = (mesh("props/box.obj"), mesh("props/tall.obj"));
    let meshes = std::collections::BTreeMap::from([
        (small.id, small.bytes.clone()),
        (tall.id, tall.bytes.clone()),
    ]);
    let night = DataLayerId(3);
    let grid = GridDesc::default();
    let world = AssetId(0xe0c4_1157);
    let mut sources = Vec::new();
    let mut statics = Vec::new();
    for (guid, cell, mesh, layer, x, z) in [
        (1, 512, small, None, 40.0, 40.0),
        (2, 513, tall, None, 170.0, 40.0),
        (3, 512, tall, Some(night), 70.0, 20.0),
    ] {
        let cell = CellId::new(0, cell, 512, 0).unwrap();
        let position = WorldPos(DVec3::new(x, 0.0, z));
        statics.push(StaticMeshObject {
            guid,
            cell,
            layer,
            mesh: mesh.id,
            material: AssetId::NONE,
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            flags: 0,
        });
        if layer.is_none() {
            sources.push(HlodSource {
                guid,
                cell,
                mesh: mesh.id,
                mesh_hash: mesh.hash,
                position,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
                materials: Vec::new(),
                material_hashes: Vec::new(),
                impostor: None,
            });
        }
    }
    let mut builder = ManifestBuilder::new(grid);
    builder.add_layer(ManifestLayer {
        id: night,
        kind: DataLayerKind::TimeOfDay,
        priority: 0,
        replicated: false,
    });
    build_hlod(
        &grid,
        world,
        &sources,
        &meshes,
        &NoHlodMaterials,
        &HlodSettings::default(),
    )
    .unwrap()
    .add_to_manifest(&mut builder);
    build_static_meshes(&grid, world, &statics)
        .unwrap()
        .add_to_manifest(&mut builder);
    // The boxes' heights: 1 m and 3 m from the ground (LGT-66).
    let at = |x| CellId::new(0, x, 512, 0).unwrap();
    builder.include_height(at(512), 0.0, 1.0);
    builder.include_height(at(513), 0.0, 3.0);
    builder.include_height(at(512), 0.0, 3.0);
    assert_eq!(*manifest_of(&files), builder.finish().unwrap());
}

/// Rooms never feed the HLOD: the exterior's proxies, their keys and the cook's record are
/// the same with them and without.
#[test]
fn rooms_leave_the_hlod_as_it_is() {
    use euc_world::{WorldManifest, HLOD_DESC_KIND, HLOD_MESH_KIND};

    // One project, so the assets keep their ids; its caches and record cleared each time.
    let project = Project::new("rooms-hlod");
    let hlod_of = |world: &str| {
        let _ = std::fs::remove_dir_all(project.path().join(".eucalyptus"));
        let (report, files) = cook(&project, world).unwrap();
        let record = std::fs::read(&report.record).unwrap();
        let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
        let mut listed = Vec::new();
        for cell in manifest.cells() {
            for payload in manifest.payloads(&cell) {
                if [HLOD_DESC_KIND, HLOD_MESH_KIND].contains(&payload.kind) {
                    listed.push((cell.id, payload));
                }
            }
        }
        let proxies: Vec<(String, Vec<u8>)> = files
            .into_iter()
            .filter(|(name, _)| name.ends_with(".mesh") || name.ends_with(".hlod_desc"))
            // The other `.mesh` files are the objects' own.
            .filter(|(name, _)| {
                listed
                    .iter()
                    .any(|(_, p)| name.starts_with(&format!("{:032x}.", p.asset.0)))
            })
            .collect();
        assert!(!proxies.is_empty() && listed.len() == proxies.len());
        (report, listed, proxies, record)
    };
    let without = hlod_of(&rooms_file(&[], &[], &EXTERIOR));
    let with = hlod_of(&rooms());
    assert_eq!((without.0.interiors, with.0.interiors), (0, 2));
    assert_eq!(with.0.proxies, without.0.proxies);
    assert_eq!(with.0.steps, without.0.steps);
    assert_eq!(with.0.rebuilt, without.0.rebuilt);
    assert_eq!(with.1, without.1, "the manifest's records of them");
    assert!(with.2 == without.2, "the proxies' bytes");
    // The record holds each step's recipe, children and output hashes: its key.
    assert!(with.3 == without.3, "the cook records");
}

#[test]
fn a_bad_room_fails_the_command_with_its_name() {
    let project = Project::new("rooms-bad");
    let with = |object: &'static str| rooms_file(&INTERIORS, &PORTALS, &[EXTERIOR[0], object]);
    let cases = [
        (
            with("(guid: 5, cell: (0, 512, 512, 0), interior: Some(1), mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))"),
            "object 5: it has a `cell` and an `interior`",
        ),
        (
            with("(guid: 5, mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))"),
            "object 5: it has no `cell` and no `interior`",
        ),
        (
            with("(guid: 5, interior: Some(1), layer: Some(3), mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))"),
            "object 5: it is in an interior and a data layer",
        ),
        (
            with("(guid: 5, interior: Some(1), impostor: Some(\"props/box.obj\"), mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))"),
            "object 5: it is in an interior and has an `impostor`",
        ),
        (
            with("(guid: 5, interior: Some(9), mesh: \"props/box.obj\", position: (12.0, 0.0, 12.0))"),
            "object 5: interior 9 is not in the world's interiors",
        ),
        (
            with("(guid: 5, interior: Some(1), mesh: \"props/box.obj\", position: (19.0, 0.0, 12.0))"),
            "object 5: its pivot is outside the bounds of its interior 1",
        ),
        // The exterior's guid again, inside. No such mesh: the guids are checked before a cook.
        (
            with("(guid: 1, interior: Some(1), mesh: \"props/none.obj\", position: (12.0, 0.0, 12.0))"),
            "object 1 is listed twice",
        ),
        // `finish`'s refusals are passed on.
        (
            rooms_file(&INTERIORS, &PORTALS[..1], &EXTERIOR),
            "has no portal",
        ),
    ];
    for (world, why) in &cases {
        let err = cook(&project, world).unwrap_err();
        assert!(err.contains(why), "{err}");
        // Nothing was written.
        assert!(!project.path().join("out").exists(), "{why}");
        assert!(!project
            .path()
            .join(euc_world_cook::HLOD_RECORD_DIR)
            .exists());
    }
    // The last, by the command with no `--out`: still refused.
    let file = project.path().join("world.hlod.ron");
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
        .args(["hlod", "--project"])
        .arg(project.path())
        .arg("--world")
        .arg(&file)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("InteriorId(2)") && stderr.contains("has no portal"),
        "{stderr}"
    );
}

/// Sets the `collision` importer setting of a project's mesh source, as the editor would.
fn collision(project: &Project, path: &str, mode: &str) {
    use euc_reflect::settings::SettingValue;

    let (_, name, version) = euc_asset_pipeline::importer_for(path).unwrap();
    let mut importer = euc_asset_db::ImporterMeta {
        name: name.into(),
        version,
        ..Default::default()
    };
    importer
        .settings
        .insert("collision".into(), SettingValue::Text(mode.into()));
    let id = euc_asset_db::AssetId::derive(euc_asset_db::AssetId(1), path);
    euc_asset_db::MetaFile::new(id, euc_asset_db::types::SCENE, importer)
        .write(&project.path().join(format!("content/{path}.meta")))
        .unwrap();
}

/// PHYS-06c: the command writes each cell's and layer's `static_colliders` payload from the
/// colliders the project's cook made, lists them in the manifest, and writes the same bytes
/// again.
#[test]
fn the_world_command_writes_static_collider_payloads() {
    use euc_physics_format::{decode_static_batch, read_header, PartShape};
    use euc_world::{payload_kind_hash, CellId, DataLayerId, WorldManifest, STATIC_COLLIDERS_KIND};

    let project = Project::new("colliders");
    collision(&project, "props/box.obj", "hull");
    let object = |guid: u32, mesh: &str, x: f64, more: &str| {
        format!(
            "(guid: {guid}, cell: (0, 512, 512, 0), mesh: \"props/{mesh}.obj\", \
             position: ({x:?}, 0.0, 40.0){more}),\n"
        )
    };
    let objects = [
        // Two boxes of one shape, then the same box twice as wide and mirrored.
        object(1, "box", 40.0, ""),
        object(
            2,
            "box",
            50.0,
            ", physics_material: 7, collision_layer: 2, user_tag: 9",
        ),
        object(3, "box", 60.0, ", scale: (-2.0, 1.0, 1.0)"),
        // No collider: its source asks for none, or the object does not collide.
        object(4, "tall", 70.0, ""),
        object(5, "box", 80.0, ", collides: false"),
        object(6, "box", 90.0, ", layer: Some(3)"),
        // In an interior: its host cell's.
        "(guid: 7, interior: Some(1), mesh: \"props/box.obj\", position: (14.0, 0.0, 13.0)),\n"
            .to_string(),
    ];
    let world = format!(
        "(world: \"e0c41157\", layers: [(id: 3, kind: TimeOfDay)], \
         interiors: [(id: 1, bounds: ((10.0, 0.0, 10.0), (18.0, 3.0, 16.0)))], \
         portals: [(id: 1, from: 1, kind: Opening, centre: (14.0, 1.1, 10.0), \
         normal: (0.0, 0.0, -1.0), half_extents: (0.5, 1.1))], objects: [\n{}])\n",
        objects.concat()
    );
    let lines = hlod(&project, &world);
    assert!(
        lines.contains(&"2 static collider payloads of 5 colliders".to_string()),
        "{lines:?}"
    );
    let files = outputs(&project);
    let (_, manifest) = files
        .iter()
        .find(|(name, _)| name.ends_with(".manifest"))
        .unwrap();
    let manifest = WorldManifest::open(manifest.clone()).unwrap();
    let cell = manifest.find(CellId::new(0, 512, 512, 0).unwrap()).unwrap();
    let mut listed = std::collections::BTreeMap::new();
    for payload in manifest.payloads(&cell) {
        if payload.kind == payload_kind_hash(STATIC_COLLIDERS_KIND) {
            let bytes = &files[&format!("{:032x}.static_colliders", payload.asset.0)];
            assert_eq!(payload.stored_bytes as usize, bytes.len());
            listed.insert(payload.layer, decode_static_batch(bytes).unwrap());
        }
    }
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[&Some(DataLayerId(3))].parts.len(), 1);
    let base = &listed[&None];
    let parts: Vec<_> = base
        .parts
        .iter()
        .map(|p| (p.shape, p.translation[0], p.material, p.layer, p.user_tag))
        .collect();
    let [one, wide] = [PartShape::Cooked(0), PartShape::Cooked(1)];
    assert_eq!(
        parts,
        [
            (one, -24.0, 0, 0, 0),
            (one, -14.0, 7, 2, 9),
            (wide, -4.0, 0, 0, 0),
            (one, -50.0, 0, 0, 0),
        ]
    );
    let width = |i: usize| {
        let header = read_header(&base.shapes[i]).unwrap();
        header.aabb_max[0] - header.aabb_min[0]
    };
    assert_eq!((base.shapes.len(), width(0), width(1)), (2, 2.0, 4.0));

    hlod(&project, &world);
    assert_eq!(outputs(&project), files);

    // The project's own physics region size is the one its colliders are cooked for: regions of
    // 300 m do not fit 128 m cells.
    std::fs::create_dir_all(project.path().join("config")).unwrap();
    std::fs::write(
        project.path().join("config/physics.ron"),
        "{\"physics.region_size_m\": 300}",
    )
    .unwrap();
    let err = cook(&project, &world).unwrap_err();
    assert!(err.contains("physics regions of 300 m"), "{err}");
}

/// LGT-66: a cell's height range covers the placed boxes of its own objects outside, layers'
/// included, rounded outward.
#[test]
fn cells_get_the_height_of_what_they_hold() {
    use euc_world::{CellId, WorldManifest};

    let project = Project::new("heights");
    let objects = [
        "(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/box.obj\", position: (40.0, 2.0, 40.0), \
         scale: (2.0, 2.0, 2.0))",
        "(guid: 2, cell: (0, 512, 512, 0), mesh: \"props/tall.obj\", layer: Some(3), \
         position: (70.0, -1.0, 20.0))",
        // A quarter turn about X: 3 m tall becomes 3 m long, and 2 m deep becomes 2 m tall.
        "(guid: 3, cell: (0, 513, 512, 0), mesh: \"props/tall.obj\", position: (170.0, 10.0, 40.0), \
         rotation: (0.70710677, 0.0, 0.0, 0.70710677))",
        "(guid: 4, cell: (1, 257, 256, 0), mesh: \"props/box.obj\", position: (384.0, 30.0, 128.0))",
        "(guid: 5, cell: (0, 512, 513, 0), mesh: \"props/box.obj\", position: (40.0, 0.1, 170.0))",
    ];
    let (_, files) = cook(&project, &rooms_file(&[], &[], &objects)).unwrap();
    let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
    let range = |level, x, y| {
        let cell = manifest.find(CellId::new(level, x, y, 0).unwrap()).unwrap();
        (cell.min_y, cell.max_y)
    };
    assert_eq!(range(0, 512, 512), (-1.0, 4.0));
    let (low, high) = range(0, 513, 512);
    assert!(
        (low - 9.0).abs() < 1e-4 && (high - 11.0).abs() < 1e-4,
        "{low} {high}"
    );
    let (low, high) = range(1, 257, 256);
    assert!(low <= 30.0 && high >= 31.0, "{low} {high}");
    // Neither 0.1 nor 1.1 is an `f32`.
    let (low, high) = range(0, 512, 513);
    let (low, high) = (f64::from(low), f64::from(high));
    assert!(low <= 0.1 && low > 0.0999, "{low}");
    assert!((1.1..1.1001).contains(&high), "{high}");
}

/// LGT-66: a room gives its height to its host, which nothing else has to be in.
#[test]
fn a_cell_with_only_a_room_gets_the_rooms_height() {
    use euc_world::{CellId, WorldManifest};

    let project = Project::new("room-heights");
    let range = |interiors: &[&str], portals: &[&str]| {
        let world = rooms_file(interiors, portals, &[EXTERIOR[1]]);
        let (_, files) = cook(&project, &world).unwrap();
        let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
        let host = manifest.find(CellId::new(0, 512, 512, 0).unwrap()).unwrap();
        (host.min_y, host.max_y)
    };
    let low = "(id: 1, bounds: ((10.0, -4.0, 10.0), (18.0, -1.0, 16.0)))";
    let high = "(id: 2, bounds: ((30.0, 5.0, 10.0), (38.0, 8.0, 16.0)))";
    let door = |id: u32, x: f64, y: f64| {
        format!(
            "(id: {id}, from: {id}, kind: Opening, centre: ({x:?}, {y:?}, 10.0), \
             normal: (0.0, 0.0, -1.0), half_extents: (0.5, 1.0))"
        )
    };
    let (one, two) = (door(1, 14.0, -2.5), door(2, 34.0, 6.5));
    assert_eq!(range(&[low], &[&one]), (-4.0, -1.0));
    assert_eq!(range(&[low, high], &[&one, &two]), (-4.0, 8.0));
}

/// LGT-66: the folder has every file `light bake` reads: each mesh a `static_meshes` payload
/// names, once, as the project's cook made it.
#[test]
fn the_cooked_meshes_are_written_beside_the_manifest() {
    use euc_asset_db::{types, AssetDb, DbSettings};
    use euc_asset_pipeline::{CookMode, CookTarget, Cooker};
    use euc_world::{StaticMeshes, WorldManifest};
    use std::collections::{BTreeMap, BTreeSet};

    let project = Project::new("meshes");
    // Two objects of one mesh, one in a layer, and a mesh only a room has.
    std::fs::write(
        project.path().join("content/props/inside.obj"),
        box_obj(0.5),
    )
    .unwrap();
    let inside = "(guid: 20, interior: Some(1), mesh: \"props/inside.obj\", \
                  position: (12.0, 0.0, 12.0))";
    let objects = [&EXTERIOR[..], &[inside]].concat();
    let (_, files) = cook(&project, &rooms_file(&INTERIORS, &PORTALS, &objects)).unwrap();
    let used: BTreeSet<_> = files
        .iter()
        .filter(|(name, _)| name.ends_with(".static_meshes"))
        .flat_map(|(_, bytes)| StaticMeshes::decode(bytes).unwrap().meshes)
        .map(|mesh| mesh.mesh)
        .collect();
    assert_eq!(used.len(), 3);
    let content = project.path().join("content");
    let mut db = AssetDb::open(&content, DbSettings::load(project.path()).unwrap()).unwrap();
    let cooked = Cooker::new(project.path(), &content)
        .unwrap()
        .cook(&mut db, &CookTarget::editor(), CookMode::Development, None)
        .unwrap();
    let made: BTreeMap<_, _> = cooked
        .sources
        .iter()
        .flat_map(|source| &source.artifacts)
        .filter(|artifact| artifact.type_id == types::MESH)
        .map(|artifact| (artifact.id, &artifact.bytes))
        .collect();
    for id in &used {
        assert_eq!(&files[&format!("{:032x}.mesh", id.0)], made[id]);
    }
    // Nothing the manifest lists is missing, and no file is left half written.
    let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
    let mut listed: Vec<_> = manifest
        .cells()
        .flat_map(|cell| manifest.payloads(&cell).collect::<Vec<_>>())
        .collect();
    listed.extend(
        manifest
            .interiors()
            .flat_map(|room| manifest.interior_payloads(&room).collect::<Vec<_>>()),
    );
    for payload in &listed {
        let prefix = format!("{:032x}.", payload.asset.0);
        let (_, bytes) = files
            .iter()
            .find(|(name, _)| name.starts_with(&prefix))
            .unwrap_or_else(|| panic!("no file for {prefix}"));
        assert_eq!(payload.stored_bytes as usize, bytes.len());
    }
    assert!(!files.keys().any(|name| name.contains(".tmp")));
    // The proxies' meshes are payloads: the other `.mesh` files are the objects'.
    let payloads: BTreeSet<_> = listed.iter().map(|payload| payload.asset.0).collect();
    let others = files.keys().filter(|name| {
        name.strip_suffix(".mesh")
            .is_some_and(|id| !payloads.contains(&u128::from_str_radix(id, 16).unwrap()))
    });
    assert_eq!(others.count(), used.len());
}

// ----- static lights, captures and material colours (LGT-68) -----

/// The rooms' world with these `lights` and `captures` in it.
fn lit_rooms(lights: &str) -> String {
    rooms().replacen("objects:", &format!("{lights} objects:"), 1)
}

const LIGHTS: &str = "lights: [
        (position: (14.0, 2.4, 13.0), kind: Point(lumens: 800.0), color: (1.0, 0.8, 0.55)),
        (position: (200.0, 30.0, 40.0), rotation: (-0.70710677, 0.0, 0.0, 0.70710677),
         kind: Rect(width: 1.2, height: 0.3, nits: 3000.0)),
        (position: (201.0, 3.0, 40.0), kind: Disc(radius: 0.2, nits: 8000.0), two_sided: true),
    ],
    captures: [
        (position: (14.0, 1.5, 13.0), half_extents: (4.0, 1.5, 3.0)),
        (position: (170.0, 1.5, 40.0), centre: (171.0, 2.0, 41.0), half_extents: (4.0, 2.0, 3.0),
         blend_m: 0.5, face_size: 64),
    ],";

/// The lists reach the payloads, and nothing else in the folder or the manifest changes: no height
/// range either, for a lamp 30 m over a box of 3 m.
#[test]
fn the_world_command_writes_static_lighting() {
    use euc_world::{
        CellId, StaticLightShape, StaticLighting, WorldManifest, STATIC_LIGHTING_KIND,
    };
    use euc_world_cook::{static_lighting_asset_id, ManifestBuilder};

    let project = Project::new("lights");
    let (none, plain) = cook(&project, &rooms()).unwrap();
    assert_eq!((none.static_lights, none.static_captures), (0, 0));
    assert!(!none
        .lines()
        .iter()
        .any(|line| line.contains("static lights")));
    assert!(!plain.keys().any(|name| name.ends_with(".static_lighting")));
    let (_, empty) = cook(&project, &lit_rooms("lights: [], captures: [],")).unwrap();
    assert!(plain == empty, "empty lists are no lists");

    let (report, mut files) = cook(&project, &lit_rooms(LIGHTS)).unwrap();
    assert_eq!((report.static_lights, report.static_captures), (3, 2));
    let lines = report.lines();
    assert_eq!(lines[1], "3 static lights, 2 captures", "{lines:?}");
    let manifest = WorldManifest::open(manifest_of(&files).clone()).unwrap();
    let world = euc_asset_db::AssetId(0xe0c4_1157);
    let mut held = Vec::new();
    for x in [512, 513] {
        let cell = CellId::new(0, x, 512, 0).unwrap();
        let record = manifest.find(cell).unwrap();
        let mut payloads = manifest.payloads(&record);
        let payload = payloads.find(|p| p.kind == STATIC_LIGHTING_KIND).unwrap();
        assert_eq!(payload.asset, static_lighting_asset_id(world, cell));
        let name = format!("{:032x}.static_lighting", payload.asset.0);
        let bytes = files.remove(&name).unwrap();
        assert_eq!(payload.stored_bytes as usize, bytes.len());
        held.push(StaticLighting::decode(&bytes).unwrap());
    }
    let [room, street] = held.as_slice() else {
        panic!("{held:?}")
    };
    assert_eq!((room.lights.len(), room.captures.len()), (1, 1));
    let lamp = &room.lights[0];
    assert_eq!(
        (lamp.intensity, lamp.shape),
        (800.0, StaticLightShape::Point)
    );
    assert!(lamp.color[0] > lamp.color[1] && lamp.color[1] > lamp.color[2]);
    let capture = &room.captures[0];
    assert_eq!(capture.centre, capture.position);
    assert_eq!((capture.blend_m, capture.face_size), (1.0, 128));
    // Brightest first: 6.3 klm of the disc's two sides, then 3.4 klm.
    let [disc, panel] = street.lights.as_slice() else {
        panic!("{street:?}")
    };
    assert_eq!(disc.shape, StaticLightShape::Disc { radius: 0.2 });
    assert!(disc.two_sided && !panel.two_sided);
    assert_eq!(panel.color, euc_world::StaticLight::unit_color([1.0; 3]));
    assert_eq!(panel.rotation.x, -0.707_106_77);
    assert_eq!(street.captures[0].centre.0.x, 171.0);
    assert_eq!(street.captures[0].face_size, 64);

    let mut without = ManifestBuilder::from_manifest(&manifest);
    assert_eq!(without.take_payloads(STATIC_LIGHTING_KIND).len(), 2);
    let name = files
        .keys()
        .find(|name| name.ends_with(".manifest"))
        .unwrap()
        .clone();
    files.insert(name, without.finish().unwrap());
    assert!(files == plain, "all the rest is as without lights");
}

#[test]
fn a_bad_light_fails_the_command_with_its_number() {
    let project = Project::new("bad-lights");
    let good = "(position: (1.0, 2.0, 3.0), kind: Point(lumens: 1.0))";
    for (list, why) in [
        (
            format!("lights: [{good}, (position: (1e9, 0.0, 0.0), kind: Point(lumens: 1.0))],"),
            "lights, entry 1: its position is outside of the world",
        ),
        (
            "lights: [(position: (1.0, 0.0, 0.0), kind: Disc(radius: 0.0, nits: 1.0))],".into(),
            "lights, entry 0: ",
        ),
        (
            "lights: [(position: (1.0, 0.0, 0.0), kind: Point(lumens: 1.0), two_sided: true)],"
                .into(),
            "lights, entry 0: a point light has no `rotation` and no `two_sided`",
        ),
        (
            "captures: [(position: (1.0, 0.0, 0.0), half_extents: (1.0, 1.0, 1.0), \
             face_size: 100)],"
                .into(),
            "captures, entry 0: ",
        ),
        (
            "lights: [(position: (1.0, 0.0, 0.0), kind: Spot(lumens: 1.0))],".into(),
            "Spot",
        ),
        (
            "lights: [(position: (1.0, 0.0, 0.0), kind: Point(lumens: 1.0), layer: 3)],".into(),
            "layer",
        ),
    ] {
        let err = cook(&project, &lit_rooms(&list)).unwrap_err();
        assert!(err.contains(why), "{why:?} is not in {err:?}");
    }
}

/// Each material an object is drawn with has its colour in the folder: objects in rooms and layers
/// too, their first material alone. One without a colour is said, and is no error.
#[test]
fn the_folder_has_the_materials_colours() {
    let project = Project::new("colours");
    let props = project.path().join("content/props");
    let mut mtl = String::new();
    for (name, kd) in [
        ("out", "0.5 0.25 0.125"),
        ("layer", "0.5 0.0 0.0"),
        ("room", "0.0 0.5 0.0"),
        ("second", "0.0 0.0 0.5"),
    ] {
        mtl.push_str(&format!("newmtl {name}\nKd {kd}\n"));
    }
    std::fs::write(props.join("paint.mtl"), mtl).unwrap();
    // One box a material, so the cook keeps all four.
    let mut obj = String::from("mtllib paint.mtl\n");
    for (i, name) in ["out", "layer", "room", "second"].iter().enumerate() {
        obj.push_str(&format!("o {name}\nusemtl {name}\n"));
        obj.push_str(&format!("v {i} 0 0\nv {i} 0 1\nv {i} 1 0\n"));
        obj.push_str(&format!("f {} {} {}\n", 3 * i + 1, 3 * i + 2, 3 * i + 3));
    }
    std::fs::write(props.join("paints.obj"), obj).unwrap();
    let paint = |name: &str| format!("\"props/paints.obj#material/{name}\"");
    let mesh = "mesh: \"props/box.obj\"";
    let out = format!(
        "(guid: 1, cell: (0, 512, 512, 0), {mesh}, position: (40.0, 0.0, 40.0), \
         materials: [{}, {}])",
        paint("out"),
        paint("second")
    );
    let layer = format!(
        "(guid: 2, cell: (0, 512, 512, 0), {mesh}, position: (44.0, 0.0, 40.0), layer: Some(3), \
         materials: [{}])",
        paint("layer")
    );
    let room = format!(
        "(guid: 3, interior: Some(1), {mesh}, position: (12.0, 0.0, 12.0), materials: [{}])",
        paint("room")
    );
    // A mesh's source is an asset, and no material.
    let odd = format!(
        "(guid: 4, cell: (0, 512, 512, 0), {mesh}, position: (48.0, 0.0, 40.0), \
         materials: [\"props/tall.obj\"])"
    );
    let world = rooms_file(&INTERIORS[..1], &PORTALS[..1], &[&out, &layer, &room, &odd]);
    let (report, files) = cook(&project, &world).unwrap();
    let mut colours: Vec<String> = files
        .iter()
        .filter(|(name, _)| name.ends_with(".bake_material"))
        .map(|(_, bytes)| String::from_utf8(bytes.clone()).unwrap())
        .collect();
    colours.sort();
    let entry = |rgb: &str| {
        format!("(albedo: ({rgb}), emission: Some((0.0, 0.0, 0.0)), one_sided: true)\n")
    };
    assert_eq!(
        colours,
        [
            entry("0.0, 0.5, 0.0"),
            entry("0.5, 0.0, 0.0"),
            entry("0.5, 0.25, 0.125"),
        ]
    );
    let why = "material props/tall.obj: the cook made no such material";
    assert_eq!(report.colourless, [why]);
    let line = format!("{why}; list it in the bake file's `materials`");
    assert!(report.lines().contains(&line), "{:?}", report.lines());

    // A colour it had in an earlier cook goes, and the others stay.
    let coloured =
        |id: &euc_asset_db::AssetId| files.contains_key(&format!("{:032x}.bake_material", id.0));
    let odd = files
        .iter()
        .filter(|(name, _)| name.ends_with(".static_meshes"))
        .flat_map(|(_, bytes)| euc_world::StaticMeshes::decode(bytes).unwrap().meshes)
        .map(|mesh| mesh.material)
        .find(|id| !coloured(id))
        .unwrap();
    let out = project.path().join("out");
    let stale = out.join(format!("{:032x}.bake_material", odd.0));
    std::fs::write(&stale, "(albedo: (1.0, 0.0, 0.0))").unwrap();
    euc_world_cook::cook_world_hlod(
        project.path(),
        &project.path().join("content"),
        &project.path().join("world.hlod.ron"),
        Some(&out),
        &euc_world_cook::HlodSettings::default(),
    )
    .unwrap();
    assert!(!stale.exists());
    assert_eq!(outputs(&project), files);
}
