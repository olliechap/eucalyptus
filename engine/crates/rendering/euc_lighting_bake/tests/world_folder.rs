//! LGT-66: `eucalyptus-cook light bake` on the folder `eucalyptus-cook world hlod --out` writes,
//! with nothing added by hand, and `--list`, which lists what it baked in the world's manifest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_asset_db::AssetId;
use euc_lighting::ProbeVolume;
use euc_lighting_bake::{
    baked_lighting_asset, baked_lighting_key_asset, cook_light_bake, interior_baked_lighting_asset,
    interior_baked_lighting_key_asset, BakePayloads, LightBakeReport, ListedPayloads,
};
use euc_world::{payload_kind_hash, CellId, InteriorId, PayloadRecord, WorldManifest};
use euc_world_cook::{
    cook_world_hlod, manifest_name, HlodSettings, ManifestBuilder, WorldHlodReport,
};

#[path = "common/slab.rs"]
mod slab;

const WORLD: AssetId = AssetId(0xe0c4_1157);
/// The room with a lightmapped slab, over cell (9, 8).
const ROOM: InteriorId = InteriorId(1);
/// The room with nothing in it, over cell (10, 8).
const LOFT: InteriorId = InteriorId(2);

fn cell(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

/// Leaf (8, 8) holds a 1 m and a 3 m box, (9, 8) a box and the room, and (10, 8) only the loft.
const OBJECTS: &str = r#"
    (guid: 1, cell: (0, 8, 8, 0), mesh: "props/box.obj", position: (4.0, 0.0, 4.0)),
    (guid: 2, cell: (0, 8, 8, 0), mesh: "props/tall.obj", position: (10.0, 0.0, 10.0)),
    (guid: 3, cell: (0, 9, 8, 0), mesh: "props/box.obj", position: (29.0, 0.0, 13.0)),
    (guid: 4, interior: Some(1), mesh: "props/slab.gltf", position: (19.0, 0.1, 3.0)),
    (guid: 5, interior: Some(1), mesh: "props/box.obj", position: (21.0, 2.0, 5.0)),
"#;
const ROOMS: &str = r#"
    interiors: [
        (id: 1, bounds: ((18.0, 0.0, 2.0), (24.0, 3.0, 8.0))),
        (id: 2, bounds: ((34.0, 500.0, 2.0), (40.0, 503.0, 8.0))),
    ],
    portals: [
        (id: 1, from: 1, kind: Door, centre: (21.0, 1.1, 2.0), normal: (0.0, 0.0, -1.0),
         half_extents: (0.5, 1.0)),
        (id: 2, from: 2, kind: Door, centre: (37.0, 501.1, 2.0), normal: (0.0, 0.0, -1.0),
         half_extents: (0.5, 1.0)),
    ],
"#;

fn world_text(id: &str, rooms: &str, objects: &str) -> String {
    format!(
        "(world: \"{id}\", grid: (leaf_size_m: 16.0, levels: 2, size_log2: 4, \
         slab_height_m: 64.0), {rooms} objects: [{objects}])"
    )
}

const DAY: &str = "(sun: Some((direction: (0.0, 0.8, 0.6), illuminance: (10.0, 10.0, 10.0))), \
                   sky_upper: (0.3, 0.4, 0.6), sky_lower: (0.05, 0.05, 0.05))";
const EVENING: &str = "(sun: Some((direction: (0.8, 0.6, 0.0), illuminance: (2.0, 1.0, 1.0))), \
                       sky_upper: (0.1, 0.1, 0.2), sky_lower: (0.01, 0.01, 0.01))";

fn bake_text(keys: &[&str], more: &str) -> String {
    format!("(keys: [{}], capture_samples: 1, {more})", keys.join(", "))
}

/// A closed box `height` metres tall, two metres across.
fn box_obj(height: f32) -> String {
    let mut text = String::from("o box\n");
    for y in [0.0, height] {
        for (x, z) in [(-1, -1), (1, -1), (1, 1), (-1, 1)] {
            text.push_str(&format!("v {x} {y} {z}\n"));
        }
    }
    text.push_str("f 1 2 3\nf 1 3 4\nf 5 7 6\nf 5 8 7\n");
    for (a, b) in [(1, 2), (2, 3), (3, 4), (4, 1)] {
        text.push_str(&format!("f {a} {} {b}\nf {a} {} {}\n", b + 4, a + 4, b + 4));
    }
    text
}

type Files = BTreeMap<String, Vec<u8>>;

/// A scratch project and the world's folder, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    /// The project, with [`OBJECTS`] and [`ROOMS`] cooked into the world's folder.
    fn cooked(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("euc-light-w-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["content/props", "config"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let write = |path: &str, text: String| std::fs::write(root.join(path), text).unwrap();
        write("content/props/box.obj", box_obj(1.0));
        write("content/props/tall.obj", box_obj(3.0));
        write("content/props/slab.gltf", slab::gltf());
        // Few rays and texels, so a bake takes a moment.
        write(
            "config/lighting-gi.ron",
            r#"{ "r.gi.bake_rays_per_probe": 16, "r.gi.bake_margin_m": 2.0,
                 "r.gi.lightmap_texels_per_m": 1.0 }"#
                .into(),
        );
        let folder = Self(root);
        folder.hlod(&world_text("e0c41157", ROOMS, OBJECTS));
        folder
    }

    fn world(&self) -> PathBuf {
        self.0.join("world")
    }

    fn hlod(&self, world: &str) -> WorldHlodReport {
        let file = self.0.join("world.ron");
        std::fs::write(&file, world).unwrap();
        cook_world_hlod(
            &self.0,
            &self.0.join("content"),
            &file,
            Some(&self.world()),
            &HlodSettings::default(),
        )
        .unwrap()
    }

    fn bake(&self, bake: &str, cells: &[CellId]) -> Result<LightBakeReport, String> {
        self.bake_to(bake, cells, BakePayloads::World)
    }

    fn bake_to(
        &self,
        bake: &str,
        cells: &[CellId],
        payloads: BakePayloads<'_>,
    ) -> Result<LightBakeReport, String> {
        let file = self.0.join("bake.ron");
        std::fs::write(&file, bake).unwrap();
        cook_light_bake(
            &self.0,
            &self.0.join("content"),
            &self.world(),
            &file,
            cells,
            None,
            payloads,
        )
    }

    fn files(&self) -> Files {
        listing(&self.world())
    }

    fn manifest_path(&self) -> PathBuf {
        self.world().join(manifest_name(WORLD))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn listing(dir: &Path) -> Files {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&path).unwrap())
        })
        .collect()
}

fn manifest(files: &Files) -> WorldManifest<Vec<u8>> {
    WorldManifest::open(files[&manifest_name(WORLD)].clone()).unwrap()
}

/// Which cell or interior lists a payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Cell(CellId),
    Room(InteriorId),
}

fn is_lighting(record: &PayloadRecord) -> bool {
    [
        euc_lighting::BAKED_LIGHTING_NAME,
        euc_lighting::BAKED_LIGHTING_KEY_NAME,
        euc_lighting::REFLECTION_CAPTURES_NAME,
        euc_lighting::REFLECTION_CAPTURE_NAME,
    ]
    .iter()
    .any(|name| payload_kind_hash(name) == record.kind)
}

/// The baked lighting a manifest lists, by asset.
fn lighting(manifest: &WorldManifest<Vec<u8>>) -> BTreeMap<AssetId, (Place, PayloadRecord)> {
    let mut out = BTreeMap::new();
    for cell in manifest.cells() {
        for record in manifest.payloads(&cell).filter(is_lighting) {
            out.insert(record.asset, (Place::Cell(cell.id), record));
        }
    }
    for room in manifest.interiors() {
        for record in manifest.interior_payloads(&room).filter(is_lighting) {
            out.insert(record.asset, (Place::Room(room.id), record));
        }
    }
    out
}

/// `manifest` with its baked lighting taken out.
fn without_lighting(manifest: &WorldManifest<Vec<u8>>) -> Vec<u8> {
    let mut builder = ManifestBuilder::from_manifest(manifest);
    for (_, (_, record)) in lighting(manifest) {
        builder.take_payloads(record.kind);
        builder.take_interior_payloads(record.kind);
    }
    builder.finish().unwrap()
}

fn listed(report: &LightBakeReport) -> (usize, usize) {
    let ListedPayloads { listed, removed } = report.listed.expect("with --list");
    (listed, removed)
}

/// The file of a payload, whatever its extension.
fn file_of(files: &Files, asset: AssetId) -> &Vec<u8> {
    let prefix = format!("{:032x}.", asset.0);
    let mut found = files.iter().filter(|(name, _)| name.starts_with(&prefix));
    let (_, bytes) = found.next().unwrap_or_else(|| panic!("no file {prefix}"));
    assert!(found.next().is_none(), "two files {prefix}");
    bytes
}

#[test]
fn a_cooked_folder_is_baked_and_listed() {
    let folder = Folder::cooked("listed");
    let before = folder.files();
    let bake = bake_text(&[DAY], "");
    let report = folder.bake(&bake, &[]).unwrap();
    let after = folder.files();
    // Three leaves' index and key, the room's, and the loft's: its probes, without a mesh.
    assert_eq!(listed(&report), (10, 0));
    let lines = report.lines();
    let [.., said, total] = lines.as_slice() else {
        panic!("{lines:?}")
    };
    assert_eq!(
        said,
        "listed 10 payloads in the world's manifest, removed 0 files"
    );
    assert!(total.starts_with("light bake: 3 cells"), "{lines:?}");
    let (old, new) = (manifest(&before), manifest(&after));
    let found = lighting(&new);
    let mut expected = BTreeMap::new();
    for at in [cell(8), cell(9), cell(10)] {
        expected.insert(baked_lighting_asset(WORLD, at), Place::Cell(at));
        expected.insert(baked_lighting_key_asset(WORLD, at, 0), Place::Cell(at));
    }
    for asset in [
        interior_baked_lighting_asset(WORLD, ROOM),
        interior_baked_lighting_key_asset(WORLD, ROOM, 0),
    ] {
        expected.insert(asset, Place::Room(ROOM));
    }
    for asset in [
        interior_baked_lighting_asset(WORLD, LOFT),
        interior_baked_lighting_key_asset(WORLD, LOFT, 0),
    ] {
        expected.insert(asset, Place::Room(LOFT));
    }
    let places: BTreeMap<_, _> = found.iter().map(|(id, (place, _))| (*id, *place)).collect();
    assert_eq!(places, expected);
    for (asset, (_, record)) in &found {
        assert_eq!(file_of(&after, *asset).len(), record.stored_bytes as usize);
    }
    // Everything else is as the world cook wrote it.
    assert!(lighting(&old).is_empty());
    assert_eq!(without_lighting(&new), before[&manifest_name(WORLD)]);
    for (name, bytes) in &before {
        assert!(*name == manifest_name(WORLD) || after[name] == *bytes);
    }

    let again = folder.bake(&bake, &[]).unwrap();
    assert_eq!(listed(&again), (10, 0));
    let total = again.lines().pop().unwrap();
    assert!(total.contains(" 0 baked"), "{total}");
    assert!(folder.files() == after, "a second run changes nothing");
}

/// The height the world cook gives a cell is the height of its probes.
#[test]
fn a_tall_cell_has_probes_to_its_top() {
    let folder = Folder::cooked("tall");
    let volume = |report: &LightBakeReport, at: CellId| {
        let baked = report.cells.iter().find(|c| c.cell == at).unwrap();
        ProbeVolume::from_bytes(&baked.probes[0].bytes).unwrap()
    };
    let bake = bake_text(&[DAY], "");
    let none = BakePayloads::None;
    let report = folder.bake_to(&bake, &[], none).unwrap();
    assert!(report.listed.is_none());
    let tall = volume(&report, cell(8));
    assert_eq!(tall.dims[1], 3, "2 m apart, over 0 to 3 m");
    let loft = volume(&report, cell(10));
    assert_eq!(loft.dims[1], 3);
    assert_eq!(loft.origin.0.y, 501.0);

    // Control: the manifest as it was before the cook gave heights.
    let read = manifest(&folder.files());
    let mut flat = ManifestBuilder::new(*read.grid());
    for cell in read.cells() {
        flat.add_flags(cell.id, cell.flags);
        for payload in read.payloads(&cell) {
            flat.add_payload(cell.id, payload);
        }
        for asset in read.dependencies(&cell) {
            flat.add_dependency(cell.id, asset);
        }
    }
    std::fs::write(folder.manifest_path(), flat.finish().unwrap()).unwrap();
    let report = folder.bake_to(&bake, &[cell(8)], none).unwrap();
    assert_eq!(volume(&report, cell(8)).dims[1], 1);
}

#[test]
fn one_cell_replaces_only_its_own() {
    let folder = Folder::cooked("one");
    folder.bake(&bake_text(&[DAY], ""), &[]).unwrap();
    let before = folder.files();
    let report = folder.bake(&bake_text(&[EVENING], ""), &[cell(9)]).unwrap();
    assert_eq!(listed(&report), (4, 0));
    let after = folder.files();
    let (old, new) = (lighting(&manifest(&before)), lighting(&manifest(&after)));
    assert_eq!(
        old.keys().collect::<Vec<_>>(),
        new.keys().collect::<Vec<_>>()
    );
    let mut changed = BTreeSet::new();
    for (asset, (place, record)) in &new {
        let same = file_of(&before, *asset) == file_of(&after, *asset);
        if [Place::Cell(cell(9)), Place::Room(ROOM)].contains(place) {
            if !same {
                changed.insert(*place);
            }
        } else {
            assert!(same, "{place:?}");
            assert_eq!(old[asset].1, *record);
        }
    }
    assert_eq!(changed.len(), 2, "the cell's and the room's: {changed:?}");
    assert_eq!(
        without_lighting(&manifest(&before)),
        without_lighting(&manifest(&after))
    );
    let names = |files: &Files| files.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&before), names(&after));
}

#[test]
fn payloads_that_are_no_more_lose_their_files() {
    let folder = Folder::cooked("fewer");
    let two = folder.bake(&bake_text(&[DAY, EVENING], ""), &[]).unwrap();
    assert_eq!(listed(&two), (15, 0));
    // Named like a payload, and listed by nobody.
    let stray = format!("{:032x}.mblk", 0x57a7);
    std::fs::write(folder.world().join(&stray), b"mine").unwrap();
    let before = folder.files();
    let one = folder.bake(&bake_text(&[DAY], ""), &[]).unwrap();
    assert_eq!(listed(&one), (10, 5));
    let after = folder.files();
    assert!(after.contains_key(&stray));
    let gone: BTreeSet<_> = before
        .keys()
        .filter(|name| !after.contains_key(*name))
        .cloned()
        .collect();
    let mut second: BTreeSet<_> = [8, 9, 10]
        .map(|x| baked_lighting_key_asset(WORLD, cell(x), 1))
        .into();
    second.insert(interior_baked_lighting_key_asset(WORLD, ROOM, 1));
    second.insert(interior_baked_lighting_key_asset(WORLD, LOFT, 1));
    let second: BTreeSet<_> = second
        .iter()
        .map(|asset| format!("{:032x}.mblk", asset.0))
        .collect();
    assert_eq!(gone, second);
    assert_eq!(lighting(&manifest(&after)).len(), 10);
}

#[test]
fn the_world_cook_says_what_it_drops() {
    let folder = Folder::cooked("drops");
    let world = world_text("e0c41157", ROOMS, OBJECTS);
    let bake = bake_text(&[DAY], "");
    folder.bake(&bake, &[]).unwrap();
    let before = folder.files();
    let report = folder.hlod(&world);
    assert_eq!((report.lighting_dropped, report.shelter_dropped), (10, 0));
    let line =
        "the new manifest leaves out 10 baked lighting payloads: run `eucalyptus-cook light \
                bake --list` again";
    assert!(
        report.lines().iter().any(|l| l == line),
        "{:?}",
        report.lines()
    );
    assert!(lighting(&manifest(&folder.files())).is_empty());
    assert_eq!(folder.hlod(&world).lighting_dropped, 0);

    let again = folder.bake(&bake, &[]).unwrap();
    let total = again.lines().pop().unwrap();
    assert!(total.contains(" 0 baked"), "{total}");
    assert!(folder.files() == before, "the folder of before");

    // `euc_world_cook` names the kinds by text: each one of lighting's is counted, in a cell and
    // in a room.
    let mut builder = ManifestBuilder::from_manifest(&manifest(&before));
    for (i, name) in [
        euc_lighting::BAKED_LIGHTING_NAME,
        euc_lighting::BAKED_LIGHTING_KEY_NAME,
        euc_lighting::REFLECTION_CAPTURES_NAME,
        euc_lighting::REFLECTION_CAPTURE_NAME,
    ]
    .iter()
    .enumerate()
    {
        let record = |asset| PayloadRecord {
            kind: payload_kind_hash(name),
            layer: None,
            asset: AssetId(asset + i as u128),
            level: 0,
            stored_bytes: 1,
            raw_bytes: 1,
        };
        builder.take_payloads(payload_kind_hash(name));
        builder.take_interior_payloads(payload_kind_hash(name));
        builder.add_payload(cell(8), record(0x100));
        builder.add_interior_payload(ROOM, record(0x200));
    }
    std::fs::write(folder.manifest_path(), builder.finish().unwrap()).unwrap();
    assert_eq!(folder.hlod(&world).lighting_dropped, 8);
}

/// `terrain shelter` adds its masks as this does; it is in a crate that lighting does not see.
#[test]
fn masks_and_baked_lighting_keep_each_other() {
    let shelter = payload_kind_hash("shelter");
    let mask = PayloadRecord {
        kind: shelter,
        layer: None,
        asset: AssetId(0x5e17),
        level: 0,
        stored_bytes: 4,
        raw_bytes: 4,
    };
    let add_mask = |folder: &Folder| {
        let mut builder = ManifestBuilder::from_manifest(&manifest(&folder.files()));
        builder.take_payloads(shelter);
        builder.add_payload(cell(8), mask);
        let name = format!("{:032x}.shelter", mask.asset.0);
        std::fs::write(folder.world().join(name), b"mask").unwrap();
        std::fs::write(folder.manifest_path(), builder.finish().unwrap()).unwrap();
    };
    let bake = bake_text(&[DAY], "");
    let folder = Folder::cooked("masks");
    add_mask(&folder);
    folder.bake(&bake, &[]).unwrap();
    let mask_first = folder.files();
    folder.hlod(&world_text("e0c41157", ROOMS, OBJECTS));
    folder.bake(&bake, &[]).unwrap();
    add_mask(&folder);
    let mask_last = folder.files();
    assert!(mask_first == mask_last, "either order, the same folder");
    let both = manifest(&mask_last);
    assert_eq!(lighting(&both).len(), 10);
    let at = both.find(cell(8)).unwrap();
    assert!(both.payloads(&at).any(|payload| payload == mask));
}

#[test]
fn a_folder_that_does_not_fit_is_refused() {
    let folder = Folder::cooked("refused");
    let bake = bake_text(&[DAY], "");
    let whole = folder.files();
    let restore = || {
        std::fs::remove_dir_all(folder.world()).unwrap();
        std::fs::create_dir_all(folder.world()).unwrap();
        for (name, bytes) in &whole {
            std::fs::write(folder.world().join(name), bytes).unwrap();
        }
    };
    let refused = |bake: &str, why: &[&str]| {
        let before = folder.files();
        let err = folder.bake(bake, &[]).unwrap_err();
        for part in why {
            assert!(err.contains(part), "{part:?} is not in {err:?}");
        }
        assert!(folder.files() == before, "{err}: the folder changed");
        restore();
    };
    let again = "run `eucalyptus-cook world hlod --out` with this folder again";

    std::fs::remove_file(folder.manifest_path()).unwrap();
    refused(
        &bake,
        &[
            "no world manifest in",
            "`eucalyptus-cook world hlod --out` writes",
        ],
    );
    std::fs::rename(folder.manifest_path(), folder.world().join("manifest.mwm")).unwrap();
    refused(&bake, &["`manifest.mwm` is no longer read: rename it"]);
    let named = bake_text(&[DAY], "world: \"abc\"");
    refused(
        &named,
        &[&manifest_name(AssetId(0xabc)), &manifest_name(WORLD)],
    );

    // A payload cut short, and a mesh and a payload that are gone.
    let ending = |ending: &str| {
        let name = whole.keys().find(|name| name.ends_with(ending)).unwrap();
        folder.world().join(name)
    };
    let statics = ending(".static_meshes");
    let bytes = std::fs::read(&statics).unwrap();
    std::fs::write(&statics, &bytes[..bytes.len() - 1]).unwrap();
    refused(&bake, &["the manifest says", again]);
    std::fs::remove_file(&statics).unwrap();
    refused(&bake, &["no file for its payload", again]);
    let read = manifest(&whole);
    let at = read.find(cell(9)).unwrap();
    let meshes: Vec<_> = read
        .dependencies(&at)
        .map(|id| folder.world().join(format!("{:032x}.mesh", id.0)))
        .filter(|path| path.exists())
        .collect();
    assert!(!meshes.is_empty());
    for path in &meshes {
        std::fs::remove_file(path).unwrap();
    }
    refused(&bake, &["no file for asset", again]);

    // What a stopped write left does not stop the bake; any other second file does.
    let left = format!("{:032x}.mesh.tmp{:032x}", 0x77, 0x88);
    let mesh = ending(".mesh");
    let mut beside = mesh.clone().into_os_string();
    beside.push(format!(".tmp{:032x}", 0x99));
    std::fs::write(folder.world().join(left), b"half").unwrap();
    std::fs::write(&beside, b"half").unwrap();
    folder.bake(&bake, &[]).unwrap();
    restore();
    std::fs::write(mesh.with_extension("bin"), b"other").unwrap();
    refused(&bake, &["has two files"]);

    // Two worlds in one folder: the bake file picks.
    let small = "(guid: 1, cell: (0, 8, 8, 0), mesh: \"props/box.obj\", position: (4.0, 0.0, 4.0))";
    folder.hlod(&world_text("e0c41158", "", small));
    let other = manifest_name(AssetId(0xe0c4_1158));
    let two = folder.files();
    let err = folder.bake(&bake, &[]).unwrap_err();
    assert!(
        err.contains(&format!("{}, {other}", manifest_name(WORLD))) && err.contains("picks one"),
        "{err}"
    );
    assert!(folder.files() == two);
    let picked = folder
        .bake(&bake_text(&[DAY], "world: \"e0c41158\""), &[])
        .unwrap();
    assert_eq!(picked.cells.len(), 1);
    let after = folder.files();
    assert_ne!(after[&other], two[&other]);
    assert_eq!(after[&manifest_name(WORLD)], two[&manifest_name(WORLD)]);
}

/// A 1 m box painted with material `name` of the colour `kd`, and its material library.
fn painted(folder: &Folder, name: &str, kd: &str) {
    let props = folder.0.join("content/props");
    let obj = format!("mtllib {name}.mtl\nusemtl {name}\n{}", box_obj(1.0));
    std::fs::write(props.join(format!("{name}.obj")), obj).unwrap();
    let mtl = format!("newmtl {name}\nKd {kd}\n");
    std::fs::write(props.join(format!("{name}.mtl")), mtl).unwrap();
}

/// A closed room in leaf (8, 8), 4 m by 3 m by 4 m, of six slabs 0.2 m thick: white, but for the
/// wall on the low side of x, which is red. Nothing else is in the world.
fn painted_room(lights: &str) -> String {
    let slabs = [
        ("white", (4.0, 0.0, 4.0), (4.0, 0.2, 4.0)),
        ("white", (4.0, 2.8, 4.0), (4.0, 0.2, 4.0)),
        ("red", (4.0, 0.0, 4.0), (0.2, 3.0, 4.0)),
        ("white", (7.8, 0.0, 4.0), (0.2, 3.0, 4.0)),
        ("white", (4.0, 0.0, 4.0), (4.0, 3.0, 0.2)),
        ("white", (4.0, 0.0, 7.8), (4.0, 3.0, 0.2)),
    ];
    let mut objects = String::new();
    for (i, (paint, (x, y, z), (w, h, d))) in slabs.into_iter().enumerate() {
        objects.push_str(&format!(
            "(guid: {}, interior: Some(1), mesh: \"props/{paint}.obj\", \
             materials: [\"props/{paint}.obj#material/{paint}\"], \
             position: ({:?}, {y:?}, {:?}), scale: ({:?}, {h:?}, {:?})),\n",
            i + 1,
            x + w * 0.5,
            z + d * 0.5,
            w * 0.5,
            d * 0.5
        ));
    }
    let more = format!(
        "interiors: [(id: 1, bounds: ((4.0, 0.0, 4.0), (8.0, 3.0, 8.0)))], \
         portals: [(id: 1, from: 1, kind: Door, centre: (6.0, 1.0, 4.0), \
         normal: (0.0, 0.0, -1.0), half_extents: (0.5, 0.9))], {lights}"
    );
    world_text("e0c41157", &more, &objects)
}

const LAMP: &str = "lights: [(position: (6.0, 1.5, 6.0), kind: Point(lumens: 800.0))],";
/// No sun, and a black sky.
const NIGHT: &str = "(to_sun: Some((0.0, -1.0, 0.0)), sky_upper: (0.0, 0.0, 0.0), \
                     sky_lower: (0.0, 0.0, 0.0))";

/// The project of [`painted_room`], with nothing cooked for its world yet.
fn painted_project(name: &str) -> Folder {
    let folder = Folder::cooked(name);
    std::fs::remove_dir_all(folder.world()).unwrap();
    painted(&folder, "white", "0.8 0.8 0.8");
    painted(&folder, "red", "0.8 0.05 0.05");
    // Probes a metre apart, and rays enough to tell their colours.
    std::fs::write(
        folder.0.join("config/lighting-gi.ron"),
        r#"{ "r.gi.bake_rays_per_probe": 512, "r.gi.bake_margin_m": 2.0,
             "r.gi.bake_probe_min_spacing_m": 1.0 }"#,
    )
    .unwrap();
    folder
}

/// Where each probe of a volume is, and the mean light of all directions that comes to it.
fn probes(bytes: &[u8]) -> Vec<([f64; 3], [f32; 3], bool)> {
    let volume = ProbeVolume::from_bytes(bytes).unwrap();
    let [nx, ny, _] = volume.dims;
    (0..volume.len())
        .map(|i| {
            let n = i as u32;
            let step = |k: u32| f64::from(k) * f64::from(volume.spacing_m);
            let o = volume.origin.0;
            let at = [
                o.x + step(n % nx),
                o.y + step(n / nx % ny),
                o.z + step(n / (nx * ny)),
            ];
            (at, volume.probes[i].coeffs[0], volume.valid[i])
        })
        .collect()
}

/// LGT-68's gate: a world file, two commands and a key without light bake a room lit by its own
/// lamp, in the colours of its own materials.
#[test]
fn a_room_is_lit_by_its_lamp() {
    let folder = painted_project("lamp");
    let bake = bake_text(&[NIGHT], "");

    folder.hlod(&painted_room(""));
    let dark = folder.bake(&bake, &[]).unwrap();
    let room = |report: &LightBakeReport| probes(&report.interiors[0].probes[0].bytes);
    let leaf = |report: &LightBakeReport| probes(&report.cells[0].probes[0].bytes);
    for (at, light, _) in room(&dark).into_iter().chain(leaf(&dark)) {
        assert_eq!(light, [0.0; 3], "{at:?} without a lamp");
    }

    let cooked = folder.hlod(&painted_room(LAMP));
    assert_eq!((cooked.static_lights, cooked.static_captures), (1, 0));
    assert_eq!(cooked.colourless, [""; 0]);
    let lines = cooked.lines();
    assert_eq!(lines[1], "1 static lights, 0 captures", "{lines:?}");
    let lit = folder.bake(&bake, &[]).unwrap();
    let room = room(&lit);
    for (at, light, valid) in &room {
        println!("{at:?} {light:?} {valid}");
        assert!(light.iter().all(|v| *v > 0.0), "{at:?} {light:?}");
    }
    // Red over green, of the probe nearest to the middle of each wall.
    let ratio = |x: f64| {
        let far = |p: &[f64; 3]| (p[0] - x).powi(2) + (p[1] - 1.5).powi(2) + (p[2] - 6.0).powi(2);
        let near = room.iter().min_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
        let (_, light, _) = near.unwrap();
        light[0] / light[1]
    };
    let (red, white) = (ratio(4.0), ratio(8.0));
    println!("red over green: {red} at the red wall, {white} across");
    assert!(red >= 1.2 * white, "{red} {white}");
    let mut outside = 0;
    for (at, light, _) in leaf(&lit) {
        if !(4.0..=8.0).contains(&at[0]) || !(4.0..=8.0).contains(&at[2]) || at[1] > 3.0 {
            assert_eq!(light, [0.0; 3], "{at:?}");
            outside += 1;
        }
    }
    assert!(outside > 100, "{outside}");

    let before = folder.files();
    let again = folder.bake(&bake, &[]).unwrap();
    let total = again.lines().pop().unwrap();
    assert!(total.contains(" 0 baked"), "{total}");
    assert!(folder.files() == before, "a second run changes nothing");
}

/// A colour of the bake file goes before the folder's, and a material without either is refused by
/// its id.
#[test]
fn the_bake_file_wins() {
    let folder = painted_project("wins");
    folder.hlod(&painted_room(LAMP));
    let colours: Vec<_> = folder
        .files()
        .into_iter()
        .filter(|(name, _)| name.ends_with(".bake_material"))
        .collect();
    let [_, _] = colours.as_slice() else {
        panic!("{colours:?}")
    };
    let (red, _) = colours
        .iter()
        .find(|(_, text)| String::from_utf8_lossy(text).contains("0.05"))
        .unwrap();
    let red = red.strip_suffix(".bake_material").unwrap();
    let light = |bake: &str| {
        let report = folder.bake_to(bake, &[], BakePayloads::None).unwrap();
        report.interiors[0].probes[0].bytes.clone()
    };
    let own = light(&bake_text(&[NIGHT], ""));
    let same = format!("materials: {{ \"{red}\": (albedo: (0.8, 0.05, 0.05), one_sided: true) }}");
    assert!(light(&bake_text(&[NIGHT], &same)) == own);
    let green = format!("materials: {{ \"{red}\": (albedo: (0.05, 0.8, 0.05), one_sided: true) }}");
    let other = probes(&light(&bake_text(&[NIGHT], &green)));
    assert!(other.iter().all(|(_, light, _)| light[1] > light[0]));

    std::fs::remove_file(folder.world().join(format!("{red}.bake_material"))).unwrap();
    let err = folder.bake(&bake_text(&[NIGHT], ""), &[]).unwrap_err();
    let why = "not in the bake file's materials, and the world's folder has no colour for it";
    let id = red.trim_start_matches('0');
    assert!(err.contains(why) && err.contains(id), "{err}");
    assert!(light(&bake_text(&[NIGHT], &same)) == own);
}
