//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! The importers read files a person or a mod brings: Tiled's XML and JSON maps and tile sets,
//! and LDtk projects. No round trip: they convert to a [`TileMapAsset`], not back to the
//! editors' formats. What they import must be an asset the runtime loads, as the cook writes it.

use std::collections::BTreeMap;

use euc_memory::CountingAllocator;
use euc_tilemap::{ChunkOptions, ChunkedMap, TileMapAsset};
use euc_tilemap_cook::{
    assemble_world, dependencies, import_ldtk, import_tiled, ldtk_levels, AssembledWorld,
    ImportError, ImportOptions, Imported, MapFormat,
};
use euc_verify_harness::fuzz::{AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// A world names two maps far apart in a few bytes, and its file has an entry for every chunk of
/// the rectangle round them, empty ones too. The format stops at 4 M entries (`MAX_CHUNK_ENTRIES`),
/// 16 bytes each once read back.
const WORLD_BOUND: AllocBound = AllocBound {
    floor: 64 << 20,
    per_byte: 16,
};

// The hand-made files of `tests/robustness.rs`: every feature of each format, small.
const TMX: &str = r#"<?xml version="1.0"?>
<map orientation="orthogonal" width="2" height="2" tilewidth="8" tileheight="8" infinite="0">
 <properties><property name="k" type="class"><properties><property name="x" type="int" value="1"/></properties></property></properties>
 <tileset firstgid="1" name="a" tilewidth="8" tileheight="8" tilecount="4" columns="2" margin="1" spacing="1">
  <image source="a.png"/>
  <tile id="1" type="wall"><animation><frame tileid="1" duration="100"/><frame tileid="2" duration="50"/></animation></tile>
 </tileset>
 <tileset firstgid="5" source="b.tsx"/>
 <group name="g" offsetx="2"><layer name="l" width="2" height="2"><data encoding="base64" compression="zlib">eJxjZGBgYGKAADYgBgAAUAAK</data></layer></group>
 <layer name="m" width="2" height="2"><data encoding="csv">1,0,2147483653,0</data></layer>
 <objectgroup name="o">
  <object id="1" type="wall" x="1" y="1" width="4" height="4" rotation="30"/>
  <object id="2" x="0" y="0"><polygon points="0,0 4,0 4,4 2,1 0,4"/></object>
  <object id="3" gid="2" x="0" y="8" width="8" height="8"/>
  <object id="4" x="0" y="0" width="3" height="2"><ellipse/></object>
 </objectgroup>
</map>"#;

const TSX: &str = r#"<tileset name="b" tilewidth="8" tileheight="8" tilecount="2" columns="2"><image source="b.png"/></tileset>"#;

const TMJ: &str = r#"{"type": "map", "orientation": "orthogonal", "width": 2, "height": 1, "tilewidth": 8,
 "tileheight": 8, "infinite": true,
 "tilesets": [{"firstgid": 1, "name": "a", "tilewidth": 8, "tileheight": 8, "tilecount": 4, "columns": 2,
  "image": "a.png", "tiles": [{"id": 0, "properties": [{"name": "wall", "type": "bool", "value": true}]}]}],
 "layers": [{"type": "tilelayer", "name": "l", "width": 2, "height": 1, "startx": 0, "starty": 0,
   "chunks": [{"x": -16, "y": 0, "width": 2, "height": 1, "data": [1, 2]}]},
  {"type": "objectgroup", "name": "o", "objects": [{"id": 1, "x": 0, "y": 0, "polyline": [{"x": 0, "y": 0}, {"x": 1, "y": 1}]}]}]}"#;

const LDTK: &str = r#"{"defs": {"tilesets": [{"uid": 1, "identifier": "T", "relPath": "t.png", "pxWid": 16,
 "pxHei": 16, "tileGridSize": 8, "spacing": 0, "padding": 0, "enumTags": [{"enumValueId": "Wall", "tileIds": [1]}]}]},
 "levels": [{"identifier": "L", "pxWid": 16, "pxHei": 8, "fieldInstances": [{"__identifier": "f", "__type": "Array<Int>", "__value": [1, 2]}],
  "layerInstances": [
   {"__identifier": "E", "__type": "Entities", "__cWid": 2, "__cHei": 1, "__gridSize": 8, "entityInstances": [
     {"__identifier": "D", "__pivot": [0.5, 0.5], "__tags": ["Solid"], "iid": "a", "width": 8, "height": 8, "px": [8, 4],
      "fieldInstances": [{"__identifier": "r", "__type": "EntityRef", "__value": {"entityIid": "a"}}]}]},
   {"__identifier": "I", "__type": "IntGrid", "__cWid": 2, "__cHei": 1, "__gridSize": 8, "__tilesetDefUid": 1,
    "intGridCsv": [1, 0], "autoLayerTiles": [{"px": [0, 0], "src": [8, 0], "f": 1, "t": 1}, {"px": [0, 0], "src": [0, 8], "f": 0}]}]}]}"#;

/// The two hand-made Tiled maps, side by side and apart.
const WORLD: &str = r#"{"type": "world", "maps": [{"fileName": "m.tmx", "x": 0, "y": 0},
 {"fileName": "n.tmx", "x": 16, "y": -8}, {"fileName": "m.tmx", "x": 40, "y": 24}],
 "properties": [{"name": "k", "type": "int", "value": 1}]}"#;

/// The project as a world: [`LDTK`]'s level with a place in it, and one at another depth.
fn ldtk_world() -> String {
    let placed = LDTK.replace(
        r#""identifier": "L","#,
        r#""identifier": "L", "worldX": 8, "worldY": -8, "worldDepth": 1,"#,
    );
    placed.replace(
        r#""levels": ["#,
        r#""worldLayout": "Free", "levels": [{"identifier": "M", "worldX": 0, "worldY": 0, "pxWid": 8, "pxHei": 8, "layerInstances": []}, "#,
    )
}

fn world(path: &str, bytes: &[u8], options: &ImportOptions) -> Result<AssembledWorld, ImportError> {
    let mut files = tsx_files(TSX.as_bytes());
    files.insert("m.tmx".into(), TMX.as_bytes().to_vec());
    files.insert(
        "n.tmx".into(),
        TMX.replace(r#"width="2""#, r#"width="2" "#).into_bytes(),
    );
    let chunks = ChunkOptions {
        chunk_cells: 16,
        min_layer_cells: 8,
    };
    assemble_world(path, bytes, None, &files, options, &chunks)
}

/// A world the cook writes must be one the runtime opens.
fn check_world(made: Result<AssembledWorld, ImportError>) {
    if let Ok(made) = made {
        opens(&made);
    }
}

fn opens(made: &AssembledWorld) {
    let len = ChunkedMap::prefix_len(&made.bytes).expect("a header");
    let map = ChunkedMap::decode(&made.bytes[..len as usize]);
    if let Err(err) = map {
        panic!("an assembled world does not open: {err}");
    }
}

fn options() -> ImportOptions {
    let mut options = ImportOptions::default();
    options.tile_flags.insert("wall".into(), 1);
    options.tile_flags.insert("Wall".into(), 2);
    options.solid.insert("wall".into());
    options.solid.insert("Solid".into());
    options
}

/// What the cook does with an import: writes the asset, which the runtime must load.
fn check(imported: Result<Imported, ImportError>) {
    if let Ok(imported) = imported {
        loads(&imported);
    }
}

fn loads(imported: &Imported) {
    if let Err(err) = TileMapAsset::from_ron(&imported.asset.to_ron()) {
        panic!("an imported map does not load: {err}");
    }
}

fn tsx_files(tsx: &[u8]) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([("b.tsx".to_string(), tsx.to_vec())])
}

#[test]
fn fuzz_decoders() {
    let options = options();
    let files = tsx_files(TSX.as_bytes());
    loads(&import_tiled("m.tmx", TMX.as_bytes(), &files, &options).unwrap());
    loads(&import_tiled("m.tmj", TMJ.as_bytes(), &files, &options).unwrap());
    loads(&import_ldtk("m.ldtk", LDTK.as_bytes(), "L", &BTreeMap::new(), &options).unwrap());
    let ldtk_world = ldtk_world();
    opens(&world("m.world", WORLD.as_bytes(), &options).unwrap());
    opens(&world("m.ldtk", ldtk_world.as_bytes(), &options).unwrap());
    let tmx_options = options.clone();
    let world_options = options.clone();
    let ldtk_world_options = options.clone();
    let tmj_options = options.clone();
    let tsx_options = options.clone();
    Fuzzer::new(Some(PROBE))
        .target(Target::new(
            "tilemap_tmx",
            [TMX.as_bytes().to_vec()],
            move |bytes| {
                let _ = dependencies(MapFormat::Tmx, "m.tmx", bytes, None);
                check(import_tiled(
                    "m.tmx",
                    bytes,
                    &tsx_files(TSX.as_bytes()),
                    &tmx_options,
                ));
            },
        ))
        .target(Target::new(
            "tilemap_tmj",
            [TMJ.as_bytes().to_vec()],
            move |bytes| {
                let _ = dependencies(MapFormat::Tmj, "m.tmj", bytes, None);
                check(import_tiled(
                    "m.tmj",
                    bytes,
                    &tsx_files(TSX.as_bytes()),
                    &tmj_options,
                ));
            },
        ))
        .target(
            Target::new("tilemap_world", [WORLD.as_bytes().to_vec()], move |bytes| {
                check_world(world("m.world", bytes, &world_options))
            })
            .alloc_bound(WORLD_BOUND),
        )
        .target(
            Target::new(
                "tilemap_ldtk_world",
                [ldtk_world.into_bytes()],
                move |bytes| check_world(world("m.ldtk", bytes, &ldtk_world_options)),
            )
            .alloc_bound(WORLD_BOUND),
        )
        // An external tile set under a fixed map that uses it.
        .target(Target::new(
            "tilemap_tsx",
            [TSX.as_bytes().to_vec()],
            move |bytes| {
                check(import_tiled(
                    "m.tmx",
                    TMX.as_bytes(),
                    &tsx_files(bytes),
                    &tsx_options,
                ));
            },
        ))
        .target(Target::new(
            "tilemap_ldtk",
            [LDTK.as_bytes().to_vec()],
            move |bytes| {
                let _ = ldtk_levels(bytes);
                let _ = dependencies(MapFormat::Ldtk, "m.ldtk", bytes, Some("L"));
                check(import_ldtk(
                    "m.ldtk",
                    bytes,
                    "L",
                    &BTreeMap::new(),
                    &options,
                ));
            },
        ))
        .run_or_panic();
}
