//! TERR-43: `eucalyptus-cook terrain shelter` cooks a world file's shelter masks and lists them in
//! the manifest `eucalyptus-cook world hlod` wrote, and a world that streams them is dry indoors.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_math::{DVec3, Quat, WorldPos};
use euc_terrain::{
    FoliagePlacement, RoadProfile, SplineKind, SplinePoint, SplineRoad, TerrainLayerId,
};
use euc_terrain_cook::{
    cook_terrain_shelter, encode_edits, shelter_asset_id, write_source_dir, SourceSet, SourceTile,
    TerrainEdit, TerrainShelterReport,
};
use euc_weather::{ShelterKind, ShelterMap, SHELTER_KIND};
use euc_world::{payload_kind_hash, CellId, CellPayloadKind, DataLayerId, GridDesc, WorldManifest};
use euc_world_cook::{cook_world_hlod, HlodSettings, WorldHlodReport};

const WORLD: AssetId = AssetId(0xe0c4_1157);
/// A house (1) with a table inside, a second roof over the same floor (2), a shed the rain comes
/// through (3), and ruins that stand while layer 5 is on (4).
const OBJECTS: &str = r#"
    (guid: 1, cell: (0, 512, 512, 0), mesh: "props/roof.obj", position: (20.0, 5.0, 20.0)),
    (guid: 2, cell: (0, 512, 512, 0), mesh: "props/roof.obj", position: (20.0, 9.0, 20.0)),
    (guid: 3, cell: (0, 512, 512, 0), mesh: "props/roof.obj", position: (50.0, 5.0, 20.0),
     shelters: false),
    (guid: 4, cell: (0, 512, 512, 0), mesh: "props/roof.obj", position: (80.0, 5.0, 20.0),
     scale: (0.5, 1.0, 1.0), rotation: (0.0, 0.70710677, 0.0, 0.70710677), layer: Some(5)),
    (guid: 9, interior: Some(1), mesh: "props/roof.obj", position: (20.0, 1.0, 20.0)),
"#;
const TERRAIN: &str = r#"(
    tiles: "terrain/town", placed: Some("terrain/town.mted"), seed: 3,
    types: [(id: 0, name: "bush", tier: GroundCover, min_spacing_m: 1.0),
            (id: 1, name: "oak", min_spacing_m: 1.0)],
    canopies: [(of: "oak", radius_m: 4.0, underside_m: 3.0, cover: 1.0)],
    states: [(layer: 5, hides: [1, 3]), (layer: 6, hides: [2])],
)"#;

/// A scratch project that is removed when the test ends.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("euc-terrain-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/props")).unwrap();
        let project = Self(dir);
        // A flat roof 10 m by 10 m, about its middle.
        project.write(
            "content/props/roof.obj",
            b"o roof\nv -5 0 -5\nv 5 0 -5\nv 5 0 5\nv -5 0 5\nf 1 3 2\nf 1 4 3\n",
        );
        let flat = SourceTile::from_fn(cell(0), 129, |_, _| 0.0);
        let sources = SourceSet::new(GridDesc::default(), vec![flat]).unwrap();
        let tiles = project.0.join("content/terrain/town");
        write_source_dir(&tiles, &sources, &BTreeMap::new()).unwrap();
        let road = SplineRoad {
            id: 1,
            kind: SplineKind::Road,
            points: [-20.0, 64.0, 150.0]
                .map(|x| SplinePoint {
                    pos: WorldPos(DVec3::new(x, 0.0, 100.0)),
                    width_m: 8.0,
                    bank_rad: 0.1,
                })
                .to_vec(),
            profile: RoadProfile::flat(0.0),
            lanes: Vec::new(),
            surface_layer: TerrainLayerId(1),
            shoulder_layer: None,
            flatten_falloff_m: 3.0,
            priority: 0,
        };
        let oak = FoliagePlacement {
            type_index: 1,
            position: WorldPos(DVec3::new(100.0, 0.0, 60.0)),
            rotation: Quat::IDENTITY,
            scale: 1.0,
        };
        let placed = [
            TerrainEdit::PlaceSpline(road),
            TerrainEdit::PlaceFoliage(vec![oak]),
        ];
        project.write("content/terrain/town.mted", &encode_edits(&placed));
        project.write("terrain.ron", TERRAIN.as_bytes());
        project.world(OBJECTS);
        project
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(path), bytes).unwrap();
    }

    fn world(&self, objects: &str) {
        let text = format!(
            "(world: \"e0c41157\", layers: [(id: 6, kind: DestructionState), (id: 5, kind: DestructionState)],
              interiors: [(id: 1, bounds: ((15.0, 0.0, 15.0), (25.0, 4.0, 25.0)))],
              portals: [(id: 1, from: 1, kind: Door, centre: (20.0, 1.0, 15.0),
                         normal: (0.0, 0.0, -1.0), half_extents: (0.5, 1.0))],
              objects: [{objects}])"
        );
        self.write("world.ron", text.as_bytes());
    }

    fn hlod(&self) -> WorldHlodReport {
        let [content, world, out] = ["content", "world.ron", "out"].map(|p| self.0.join(p));
        let settings = HlodSettings::default();
        cook_world_hlod(&self.0, &content, &world, Some(&out), &settings).unwrap()
    }

    fn shelter(&self) -> Result<TerrainShelterReport, String> {
        let [content, world, terrain, out] =
            ["content", "world.ron", "terrain.ron", "out"].map(|p| self.0.join(p));
        cook_terrain_shelter(&self.0, &content, &world, &terrain, &out)
    }

    fn outputs(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(self.0.join("out"))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                (name, std::fs::read(entry.path()).unwrap())
            })
            .collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cell(x: u32) -> CellId {
    CellId::new(0, 512 + x, 512, 0).unwrap()
}

#[test]
fn the_masks_are_written_listed_and_read_by_the_running_world() {
    let project = Project::new("streamed");
    project.hlod();
    let plain = project.outputs();
    let report = project.shelter().unwrap();
    assert_eq!((report.masks, report.layer_masks, report.meshes), (1, 1, 3));
    assert_eq!(report.without, [] as [&str; 0]);
    let files = project.outputs();
    let manifest =
        WorldManifest::open(&files["000000000000000000000000e0c41157.manifest"][..]).unwrap();
    let record = manifest.find(cell(0)).unwrap();
    let mut kind = ShelterKind::new(GridDesc::default(), false);
    let mut world = World::new(WorldDesc::default());
    let mut listed = Vec::new();
    for payload in manifest.payloads(&record) {
        if payload.kind == payload_kind_hash(SHELTER_KIND) {
            assert_eq!(
                payload.asset,
                shelter_asset_id(WORLD, cell(0), payload.layer)
            );
            let bytes = &files[&format!("{:032x}.shelter", payload.asset.0)];
            assert_eq!(payload.stored_bytes as usize, bytes.len());
            kind.on_loaded(cell(0), payload.layer, bytes, &mut world)
                .unwrap();
            listed.push(payload.layer);
        }
    }
    // Layer 6 takes a roof from over another, which changes nothing: no mask.
    assert_eq!(listed, [None, Some(DataLayerId(5))]);
    let exposure = |world: &World| {
        // In the house, in the shed, under where the ruins stand, off the end of their turned roof,
        // under the oak and in the open.
        let map = world.resource::<ShelterMap>().unwrap();
        [
            (20.0, 20.0),
            (50.0, 20.0),
            (80.0, 20.0),
            (80.0, 23.5),
            (100.0, 60.0),
            (110.0, 20.0),
        ]
        .map(|(x, z)| map.exposure_at(WorldPos(DVec3::new(x, 0.0, z))).unwrap())
    };
    // The whole of layer 5's state is a mask of the cell's own.
    kind.on_activate(cell(0), &mut world);
    let ruined = exposure(&world);
    kind.on_layer_deactivate(cell(0), DataLayerId(5), &mut world);
    assert_eq!(exposure(&world), [0.0, 1.0, 1.0, 1.0, 0.0, 1.0]);
    // The roof above still keeps the house dry. The ruins are 10 m along Z, not X, by 5 m.
    assert_eq!(ruined, [0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
    // A banked road sheds what lands on it, and the level ground does not.
    let map = world.resource::<ShelterMap>().unwrap();
    let capacity = |z| map.capacity_at(WorldPos(DVec3::new(60.0, 0.0, z))).unwrap();
    assert!(capacity(100.0) < 0.1 && capacity(60.0) == 1.0);

    // Both layers on: both roofs over the house are gone, which no mask says.
    let warnings = report.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("data layers 5, 6 can be active together, 100 of"),
        "{warnings:?}"
    );

    // Nothing but the manifest changed, and the masks are new.
    for (name, bytes) in &plain {
        assert!(
            name.ends_with(".manifest") || files[name] == *bytes,
            "{name}"
        );
    }
    assert_eq!(files.len(), plain.len() + 2);

    // Again: every step from the cache, and the same files.
    let again = project.shelter().unwrap();
    assert_eq!((again.rebuilt, again.removed), (0, 0));
    assert_eq!(project.outputs(), files);

    // The order the types are written in is nothing: their ids are.
    let (bush, oak) = (
        r#"(id: 0, name: "bush", tier: GroundCover, min_spacing_m: 1.0)"#,
        r#"(id: 1, name: "oak", min_spacing_m: 1.0)"#,
    );
    let turned = TERRAIN
        .replace(bush, "FIRST")
        .replace(oak, bush)
        .replace("FIRST", oak);
    assert_ne!(turned, TERRAIN);
    project.write("terrain.ron", turned.as_bytes());
    assert_eq!(project.shelter().unwrap().rebuilt, 0);
    assert_eq!(project.outputs(), files);

    // The world cook writes a manifest without them and says so; this one puts them back.
    let hlod = project.hlod();
    assert_eq!(hlod.shelter_dropped, 2);
    assert!(hlod
        .lines()
        .iter()
        .any(|l| l.contains("eucalyptus-cook terrain shelter")));
    project.shelter().unwrap();
    assert_eq!(project.outputs(), files);

    // A state that no longer is takes its mask along.
    project.write("terrain.ron", br#"(tiles: "terrain/town")"#);
    project.world(OBJECTS.replace("layer: Some(5)", "layer: Some(6)").as_str());
    project.hlod();
    project.shelter().unwrap();
    project.world(OBJECTS);
    let stale = project.shelter().unwrap_err();
    assert!(
        stale.contains("its static meshes are not the world file's"),
        "{stale}"
    );
    project.hlod();
    let bare = project.shelter().unwrap();
    assert_eq!(
        bare.without,
        ["splines", "foliage types", "canopies", "layer states"]
    );
    assert_eq!((bare.layer_masks, bare.conflicts.len()), (1, 0));
}

#[test]
fn masks_that_no_longer_are_lose_their_files() {
    let project = Project::new("removed");
    project.hlod();
    project.shelter().unwrap();
    let mask = shelter_asset_id(WORLD, cell(0), Some(DataLayerId(5)));
    let name = format!("{:032x}.shelter", mask.0);
    assert!(project.outputs().contains_key(&name));
    // A manifest that lists the mask of a cell whose terrain is gone.
    let tiles = project.0.join("content/terrain/town");
    std::fs::remove_dir_all(&tiles).unwrap();
    let next = SourceTile::from_fn(cell(1), 129, |_, _| 0.0);
    let sources = SourceSet::new(GridDesc::default(), vec![next]).unwrap();
    write_source_dir(&tiles, &sources, &BTreeMap::new()).unwrap();
    let report = project.shelter().unwrap();
    assert_eq!(
        (report.masks, report.layer_masks, report.removed),
        (1, 0, 2)
    );
    let files = project.outputs();
    assert!(!files.contains_key(&name));
    assert_eq!(
        files
            .keys()
            .filter(|name| name.ends_with(".shelter"))
            .count(),
        1
    );
}

#[test]
fn what_does_not_fit_the_world_is_refused_by_its_name() {
    let project = Project::new("refused");
    let missing = project.shelter().unwrap_err();
    assert!(
        missing.contains("run `eucalyptus-cook world hlod --out`"),
        "{missing}"
    );
    project.hlod();
    let before = project.outputs();
    for (from, to, why) in [
        (
            "of: \"oak\"",
            "of: \"elm\"",
            "\"elm\", which is no foliage type",
        ),
        (
            "name: \"bush\"",
            "name: \"oak\"",
            "which two foliage types are called",
        ),
        ("id: 1, ", "", "foliage type \"oak\" has no `id`"),
        ("id: 1", "id: 0", "\"bush\" and \"oak\" both have id 0"),
        ("id: 1", "id: 2", "no type has id 1, and \"oak\" has 2"),
        (
            "hides: [2]",
            "hides: [77]",
            "hides object 77, which the world has not",
        ),
        ("hides: [2]", "hides: [4]", "which belongs to a data layer"),
        ("hides: [2]", "hides: [9]", "which is in an interior"),
        (
            "layer: 6",
            "layer: 8",
            "data layer 8, which the world has not",
        ),
        ("layer: 6", "layer: 5", "two states for data layer 5"),
        ("seed: 3", "sed: 3", "sed"),
        ("terrain/town\"", "../outside\"", "outside"),
        ("terrain/town.mted", "terrain/none.mted", "none.mted"),
    ] {
        assert!(TERRAIN.contains(from), "{from}");
        project.write("terrain.ron", TERRAIN.replace(from, to).as_bytes());
        let err = project.shelter().unwrap_err();
        assert!(err.contains(why), "{from} to {to}: {err}");
    }
    project.write("terrain.ron", TERRAIN.as_bytes());

    // A roof that moved within its cell keeps the payload's id and length.
    project.world(&OBJECTS.replace("(20.0, 9.0, 20.0)", "(21.0, 9.0, 20.0)"));
    let err = project.shelter().unwrap_err();
    assert!(
        err.contains("its static meshes are not the world file's"),
        "{err}"
    );
    project.world(OBJECTS);
    let layers = std::fs::read_to_string(project.0.join("world.ron")).unwrap();
    project.write(
        "world.ron",
        layers
            .replace("id: 6, kind", "priority: 2, id: 6, kind")
            .as_bytes(),
    );
    let err = project.shelter().unwrap_err();
    assert!(
        err.contains("its data layers are not the world file's"),
        "{err}"
    );
    assert_eq!(project.outputs(), before);
}

#[test]
fn the_command_prints_its_report_and_warns_apart() {
    let project = Project::new("printed");
    project.hlod();
    let run = |flags: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-terrain"));
        command.arg("shelter").arg("--project").arg(&project.0);
        for flag in flags {
            let (name, path) = flag.split_once('=').unwrap();
            command.arg(name).arg(project.0.join(path));
        }
        let out = command.output().unwrap();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        (out.status.code(), text(out.stdout), text(out.stderr))
    };
    let (code, stdout, stderr) = run(&["--world=world.ron", "--terrain=terrain.ron", "--out=out"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stdout.starts_with("world e0c41157 shelter: 1 cell masks, 1 layer masks, 3 meshes; "),
        "{stdout}"
    );
    assert!(stderr.starts_with("warning: cell "), "{stderr}");
    let (code, _, stderr) = run(&["--world=world.ron", "--out=out"]);
    assert_eq!(code, Some(64));
    assert!(
        stderr.contains("needs --world FILE, --terrain FILE"),
        "{stderr}"
    );
}
