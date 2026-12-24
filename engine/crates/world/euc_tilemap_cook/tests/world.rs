//! Worlds joined into one chunked map (TILE-18). Every map, project and world file here is
//! generated: small, of made-up tiles, and different for each seed.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::{Rng, StreamId};
use euc_tilemap::{
    CellRead, ChunkOptions, ChunkedMap, DrawPass, LayerRef, MemoryChunkSource, ObjectShape,
    PixelRect, PropertyValue, StreamMargins, StreamedTileMap, TileMapAsset, WORLD_MAPS_LAYER,
    WORLD_MAP_KIND,
};
use euc_tilemap_cook::{
    assemble_world, dependencies, import_ldtk, import_tiled, AssembledWorld, ImportError,
    ImportOptions, MapFormat,
};

type Files = BTreeMap<String, Vec<u8>>;

const T: i64 = 8;

fn chunks(min_layer_cells: u32) -> ChunkOptions {
    ChunkOptions {
        chunk_cells: 16,
        min_layer_cells,
    }
}

fn options() -> ImportOptions {
    let mut options = ImportOptions::default();
    options.above.insert("roof".into());
    options.solid.insert("wall".into());
    options
}

fn set(name: &str) -> String {
    format!(
        r#"<tileset name="{name}" tilewidth="8" tileheight="8" tilecount="16" columns="4"><image source="{name}.png"/></tileset>"#
    )
}

/// A `.world` file of maps at pixel positions.
fn world_json(maps: &[(&str, i64, i64)]) -> String {
    let maps: Vec<String> = maps
        .iter()
        .map(|(name, x, y)| format!(r#"{{"fileName": "{name}", "x": {x}, "y": {y}}}"#))
        .collect();
    format!(
        r#"{{"maps": [{}], "onlyShowAdjacentMaps": false, "type": "world",
            "properties": [{{"name": "season", "type": "string", "value": "dry"}}]}}"#,
        maps.join(", ")
    )
}

fn join(world: &str, files: &Files, min_layer_cells: u32) -> Result<AssembledWorld, ImportError> {
    assemble_world(
        "w/all.world",
        world.as_bytes(),
        None,
        files,
        &options(),
        &chunks(min_layer_cells),
    )
}

/// A map of `w` by `h` cells with `layers` in order, each (name, attributes, cells).
fn tmx(w: u32, h: u32, layers: &[(&str, &str, Vec<u32>)], rest: &str) -> String {
    let layers: String = layers
        .iter()
        .map(|(name, attrs, cells)| {
            let cells: Vec<String> = cells.iter().map(u32::to_string).collect();
            format!(
                r#"<layer name="{name}" width="{w}" height="{h}" {attrs}><data encoding="csv">{}</data></layer>"#,
                cells.join(",")
            )
        })
        .collect();
    format!(
        r#"<map orientation="orthogonal" width="{w}" height="{h}" tilewidth="8" tileheight="8">
 <tileset firstgid="1" source="a.tsx"/><tileset firstgid="17" source="b.tsx"/>{layers}{rest}</map>"#
    )
}

/// Everything a map draws in `view` with its corner at `origin`: pass, place in the pass, where,
/// which tile set by name, tile and flip.
type Draw = (usize, i32, i32, String, u16, u8);

fn draws(asset: &TileMapAsset, view: PixelRect, origin: (i32, i32)) -> Vec<Draw> {
    let mut out = Vec::new();
    for (pass, which) in [DrawPass::Below, DrawPass::Above].into_iter().enumerate() {
        let got = asset
            .map
            .visible_sets(&asset.tilesets, view, origin, 0, which, None);
        out.extend(got.into_iter().map(|d| {
            let set = asset.tilesets[usize::from(d.set)].name.clone();
            (pass, d.x, d.y, set, d.tile, d.flip)
        }));
    }
    out
}

/// What the world draws is what its maps draw where it puts them: the same tiles, and on every
/// pixel in the same order. Over random maps with their layers in different orders, missing,
/// empty, off the maps' grid, of two tile sets and flipped, some off the world's grid.
#[test]
fn a_world_draws_what_its_maps_draw() {
    for seed in 0..40 {
        let mut rng = Rng::stream(seed, StreamId::from_name("tile_world"));
        let mut files = Files::from([
            ("w/a.tsx".to_string(), set("a").into_bytes()),
            ("w/b.tsx".to_string(), set("b").into_bytes()),
        ]);
        let mut listed = Vec::new();
        // A row of maps of different sizes, starting off to one side of (0, 0).
        let mut x = -i64::from(rng.range_u32(0..40)) * T;
        for m in 0..5 {
            let (w, h) = (rng.range_u32(3..30), rng.range_u32(3..30));
            let mut names = vec!["ground", "deco", "roof", "walls"];
            for i in (1..names.len()).rev() {
                names.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
            }
            names.truncate(rng.range_u32(1..5) as usize);
            let layers: Vec<_> = names
                .into_iter()
                .map(|name| {
                    let gids = match rng.range_u32(0..4) {
                        0 => 0..1,   // empty
                        1 => 0..17,  // one set
                        2 => 17..33, // the other
                        _ => 0..33,
                    };
                    let cells = (0..w * h)
                        .map(|_| match rng.range_u32(gids.clone()) {
                            0 => 0,
                            gid => gid | (rng.range_u32(0..8) << 29),
                        })
                        .collect();
                    let attrs = match rng.range_u32(0..4) {
                        0 => r#"offsetx="3" offsety="-9""#,
                        1 => r#"offsetx="16""#,
                        _ => "",
                    };
                    (name, attrs, cells)
                })
                .collect();
            let name = format!("m{m}.tmx");
            files.insert(format!("w/{name}"), tmx(w, h, &layers, "").into_bytes());
            let nudge = i64::from(rng.range_u32(0..8) == 0) * 5;
            let y = i64::from(rng.range_u32(0..20)) * T;
            listed.push((name, x + nudge, y));
            // Room for the offsets, so no two maps fill a cell.
            x += i64::from(w + 4) * T;
        }
        let refs: Vec<_> = listed
            .iter()
            .map(|(n, x, y)| (n.as_str(), *x, *y))
            .collect();
        let world = world_json(&refs);
        // Streamed and whole layers alike.
        let min = [1, 900, 1 << 30][seed as usize % 3];
        let bytes = join(&world, &files, min).unwrap().bytes;
        let joined = ChunkedMap::load_whole(&bytes).unwrap();
        assert!(joined.tilesets.len() <= 2);
        let corner = corner(&joined);

        for (name, x, y) in &refs {
            let path = format!("w/{name}");
            let alone = import_tiled(&path, &files[&path], &files, &options()).unwrap();
            let origin = ((x - corner.0) as i32, (y - corner.1) as i32);
            let (w, h) = (alone.asset.width * 8, alone.asset.height * 8);
            // The map and its layers' offsets, and nothing of its neighbours'.
            let view = PixelRect::new(origin.0, origin.1 - 9, w + 16, h + 9);
            let mut want = draws(&alone.asset, view, origin);
            let mut got = draws(&joined, view, (0, 0));
            // Tiles of one place keep their order; places come in any.
            want.sort_by_key(|d| (d.0, d.2, d.1));
            got.sort_by_key(|d| (d.0, d.2, d.1));
            assert!(got == want, "seed {seed}, {name}");
        }
        assert_eq!(join(&world, &files, min).unwrap().bytes, bytes);
    }
}

/// Where the joined map's corner is in the world's pixels.
fn corner(asset: &TileMapAsset) -> (i64, i64) {
    let listing = asset.map.object_layer(WORLD_MAPS_LAYER).unwrap();
    match (&listing.properties["x"], &listing.properties["y"]) {
        (PropertyValue::Int(x), PropertyValue::Int(y)) => (*x, *y),
        other => panic!("{other:?}"),
    }
}

fn two_sets() -> Files {
    Files::from([
        ("w/a.tsx".to_string(), set("a").into_bytes()),
        ("w/b.tsx".to_string(), set("b").into_bytes()),
    ])
}

/// Maps of one shape join into the shape's layers, not a set of layers each.
#[test]
fn maps_with_the_same_layers_share_the_worlds() {
    let mut files = two_sets();
    let full = |gid: u32| vec![gid; 16];
    files.insert(
        "w/0.tmx".into(),
        tmx(4, 4, &[("ground", "", full(1)), ("roof", "", full(17))], "").into_bytes(),
    );
    // No ground tiles here, a detail layer the first map lacks, and the roof.
    files.insert(
        "w/1.tmx".into(),
        tmx(
            4,
            4,
            &[
                ("ground", "", full(0)),
                ("detail", "", full(2)),
                ("roof", "", full(18)),
            ],
            "",
        )
        .into_bytes(),
    );
    let world = world_json(&[("0.tmx", 0, 0), ("1.tmx", 32, 0), ("0.tmx", 64, 0)]);
    let out = join(&world, &files, 1).unwrap();
    assert_eq!(out.warnings, Vec::<String>::new());
    let asset = ChunkedMap::load_whole(&out.bytes).unwrap();
    let names: Vec<&str> = asset.map.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert_eq!((asset.width, asset.height), (12, 4));
    assert_eq!(
        asset.properties["season"],
        PropertyValue::Text("dry".into())
    );
    let ground = asset.map.layer("ground").unwrap();
    assert_eq!(
        (ground.tiles.get(3, 0), ground.tiles.get(8, 0)),
        (Some(0), Some(0))
    );
}

/// Objects move with their maps, get ids no other map's have, and keep their references; the
/// maps themselves are listed with their properties.
#[test]
fn objects_and_maps_are_placed_and_renumbered() {
    let mut files = two_sets();
    let rest = r#"<properties><property name="music" value="calm"/></properties>
      <objectgroup name="things" offsetx="1">
       <object id="7" name="door" type="wall" x="8" y="8" width="8" height="8"><properties>
         <property name="to" type="object" value="9"/><property name="lost" type="object" value="80"/>
       </properties></object>
       <object id="9" name="key" x="2" y="2"><point/></object>
       <object id="11" name="sign" gid="17" x="0" y="8" width="8" height="8"/>
      </objectgroup>"#;
    let cells = vec![17; 4];
    files.insert(
        "w/0.tmx".into(),
        tmx(2, 2, &[("g", "", cells.clone())], rest).into_bytes(),
    );
    // Only set b here, so its index differs from the first map's.
    files.insert(
        "w/1.tmx".into(),
        tmx(2, 2, &[("g", "", cells)], rest)
            .replace(r#"<tileset firstgid="1" source="a.tsx"/>"#, "")
            .into_bytes(),
    );
    let world = world_json(&[("0.tmx", -16, 0), ("1.tmx", 16, 32)]);
    let asset = ChunkedMap::load_whole(&join(&world, &files, 1).unwrap().bytes).unwrap();
    assert_eq!(corner(&asset), (-16, 0));
    let maps = asset.map.object_layer(WORLD_MAPS_LAYER).unwrap();
    let listed: Vec<_> = maps
        .objects
        .iter()
        .map(|o| (o.name.as_str(), o.x, o.y, o.shape.clone(), o.solid))
        .collect();
    let rect = ObjectShape::Rect {
        width: 16.0,
        height: 16.0,
    };
    assert_eq!(
        listed,
        [
            ("w/0.tmx", 0.0, 0.0, rect.clone(), false),
            ("w/1.tmx", 32.0, 32.0, rect, false)
        ]
    );
    assert!(maps
        .objects
        .iter()
        .all(|o| o.kind == WORLD_MAP_KIND
            && o.properties["music"] == PropertyValue::Text("calm".into())));

    let things = asset.map.object_layer("things").unwrap();
    assert_eq!(things.objects.len(), 6, "one layer for both maps");
    for (map, at) in [(0, (0.0, 0.0)), (3, (32.0, 32.0))] {
        let [door, key, sign] = &things.objects[map..map + 3] else {
            panic!()
        };
        assert_eq!((door.x, door.y), (at.0 + 9.0, at.1 + 8.0));
        assert!(door.solid);
        assert_eq!(door.properties["to"], PropertyValue::Object(key.id));
        assert_eq!(door.properties["lost"], PropertyValue::Object(0));
        let ObjectShape::Tile { set, tile, .. } = sign.shape else {
            panic!()
        };
        assert_eq!(
            (asset.tilesets[usize::from(set)].name.as_str(), tile),
            ("b", 0)
        );
    }
    let ids: std::collections::BTreeSet<_> = asset
        .map
        .objects
        .iter()
        .flat_map(|l| &l.objects)
        .map(|o| o.id)
        .collect();
    assert_eq!(ids.len(), 8);
}

/// A world whose layers no map may import: more than 16 M cells each, streamed at its far end.
#[test]
fn a_world_past_the_import_limit_streams() {
    let mut files = two_sets();
    let cells: Vec<u32> = (0..32 * 32).map(|i| 1 + i % 16).collect();
    files.insert(
        "w/m.tmx".into(),
        tmx(32, 32, &[("ground", "", cells)], "").into_bytes(),
    );
    let far = 6000 * T;
    let world = world_json(&[("m.tmx", 0, 0), ("m.tmx", far, far), ("m.tmx", 0, far)]);
    let bytes = join(&world, &files, 65_536).unwrap().bytes;
    assert!(
        bytes.len() < 4 << 20,
        "{} bytes: empty chunks take none",
        bytes.len()
    );
    let prefix = ChunkedMap::prefix_len(&bytes).unwrap() as usize;
    let map = ChunkedMap::decode(&bytes[..prefix]).unwrap();
    let ground = *map.streamed_layer(LayerRef::Tile(0)).unwrap();
    assert_eq!((ground.width, ground.height), (6032, 6032));
    assert!(u64::from(ground.width) * u64::from(ground.height) > 1 << 24);
    // Whole, it would be larger than a map may be: refused, not allocated.
    let err = ChunkedMap::load_whole(&bytes).unwrap_err();
    assert!(err.to_string().contains("too large to hold whole"), "{err}");

    let sets = map.asset().tilesets.clone();
    let margins = StreamMargins {
        load_px: 64,
        unload_px: 128,
    };
    let mut streamed = StreamedTileMap::new(map, margins).unwrap();
    let mut source = MemoryChunkSource::new(Arc::<[u8]>::from(bytes));
    let view = PixelRect::new(far as i32 - 16, far as i32 - 16, 64, 64);
    for _ in 0..20 {
        streamed.update(&[view], (0, 0), &mut source);
    }
    assert!(streamed.ready(view, (0, 0)));
    let drawn = streamed.visible_sets(&sets, view, (0, 0), 0, DrawPass::Below, None);
    assert_eq!(
        drawn.len(),
        36,
        "six by six cells of the map at the far corner"
    );
    assert_eq!((drawn[7].x, drawn[7].y, drawn[7].tile), (24, 24, 1));
    assert_eq!(streamed.tile(0, 6001, 6000), CellRead::Cell(1));
}

#[test]
fn parallax_layers_stay_each_maps_own() {
    let mut files = two_sets();
    let sky = r#"parallaxx="0.5" offsetx="4""#;
    files.insert(
        "w/m.tmx".into(),
        tmx(2, 2, &[("sky", sky, vec![1; 4]), ("g", "", vec![2; 4])], "").into_bytes(),
    );
    let world = world_json(&[("m.tmx", 0, 0), ("m.tmx", 160, 0)]);
    let asset = ChunkedMap::load_whole(&join(&world, &files, 1).unwrap().bytes).unwrap();
    let skies: Vec<_> = asset
        .map
        .layers
        .iter()
        .filter(|l| l.name == "sky")
        .collect();
    let mut offsets: Vec<_> = skies.iter().map(|l| l.offset).collect();
    offsets.sort();
    assert_eq!(offsets, [(4, 0), (84, 0)]);
    assert_eq!(asset.map.layers.len(), 3);
    // With the view's corner on the second map's, its sky is where the map alone draws it.
    let alone = import_tiled("w/m.tmx", &files["w/m.tmx"], &files, &options()).unwrap();
    let want = draws(&alone.asset, PixelRect::new(0, 0, 32, 32), (0, 0));
    let got = draws(&asset, PixelRect::new(160, 0, 32, 32), (0, 0));
    assert!(want.iter().all(|d| got.contains(d)), "{want:?} {got:?}");
}

#[test]
fn an_endless_map_is_placed_by_its_own_origin() {
    let mut files = two_sets();
    files.insert(
        "w/e.tmx".into(),
        br#"<map orientation="orthogonal" width="2" height="2" tilewidth="8" tileheight="8" infinite="1">
 <tileset firstgid="1" source="a.tsx"/><layer name="g" width="2" height="2"><data encoding="csv">
 <chunk x="-16" y="0" width="2" height="1">1,2</chunk></data></layer></map>"#
            .to_vec(),
    );
    files.insert(
        "w/m.tmx".into(),
        tmx(2, 1, &[("g", "", vec![3, 4])], "").into_bytes(),
    );
    let world = world_json(&[("e.tmx", 128, 0), ("m.tmx", 16, 0)]);
    let asset = ChunkedMap::load_whole(&join(&world, &files, 1).unwrap().bytes).unwrap();
    // The chunk is 16 cells left of the map's place: at world pixel 0.
    assert_eq!(corner(&asset), (0, 0));
    let g = asset.map.layer("g").unwrap();
    assert_eq!(g.tiles.tiles, [0, 1, 2, 3]);
}

/// An LDtk project of levels: identifier, x, y, depth, and the entity in it refers to `to`.
fn ldtk(levels: &[(&str, i64, i64, i64, &str)], layout: &str) -> String {
    let levels: Vec<String> = levels
        .iter()
        .map(|(name, x, y, depth, to)| format!(
            r#"{{"identifier": "{name}", "worldX": {x}, "worldY": {y}, "worldDepth": {depth}, "pxWid": 16, "pxHei": 8,
  "externalRelPath": null, "fieldInstances": [{{"__identifier": "music", "__type": "String", "__value": "{name}"}}],
  "layerInstances": [
   {{"__identifier": "Things", "__type": "Entities", "__cWid": 2, "__cHei": 1, "__gridSize": 8, "entityInstances": [
     {{"__identifier": "Door", "__pivot": [0, 0], "__tags": [], "iid": "door-{name}", "width": 8, "height": 8, "px": [8, 0],
      "fieldInstances": [{{"__identifier": "to", "__type": "EntityRef", "__value": {{"entityIid": "door-{to}"}}}}]}}]}},
   {{"__identifier": "Walls", "__type": "IntGrid", "__cWid": 2, "__cHei": 1, "__gridSize": 8, "__tilesetDefUid": 1,
    "intGridCsv": [1, 2], "autoLayerTiles": [{{"px": [0, 0], "src": [8, 0], "f": 1, "t": 1}}]}}]}}"#
        ))
        .collect();
    format!(
        r#"{{"defs": {{"tilesets": [{{"uid": 1, "identifier": "T", "relPath": "t.png", "pxWid": 16, "pxHei": 16,
 "tileGridSize": 8, "spacing": 0, "padding": 0, "enumTags": []}}]}}, "worldLayout": "{layout}", "worlds": [], "levels": [{}]}}"#,
        levels.join(",\n")
    )
}

fn join_ldtk(project: &str, world: Option<&str>, files: &Files) -> Result<TileMapAsset, String> {
    let bytes = project.as_bytes();
    assemble_world("p.ldtk", bytes, world, files, &options(), &chunks(1))
        .map_err(|e| e.to_string())
        .map(|w| ChunkedMap::load_whole(&w.bytes).unwrap())
}

#[test]
fn an_ldtk_world_joins_its_levels() {
    let project = ldtk(&[("A", -16, 0, 0, "B"), ("B", 8, 8, 0, "A")], "Free");
    let asset = join_ldtk(&project, None, &Files::new()).unwrap();
    assert_eq!(
        (corner(&asset), asset.width, asset.height),
        ((-16, 0), 5, 2)
    );
    assert_eq!(asset.values.len(), 1);
    assert_eq!(asset.values[0].values, [1, 2, 0, 0, 0, 0, 0, 0, 1, 2]);
    assert_eq!(asset.map.layers.len(), 1);
    assert_eq!(asset.map.layers[0].tiles.get(3, 1), Some(1));
    // A reference into the other level is an object now, not a name.
    let (a, b) = (
        asset.map.object_named("door-A").unwrap(),
        asset.map.object_named("door-B").unwrap(),
    );
    assert_eq!(a.properties["to"], PropertyValue::Object(b.id));
    assert_eq!(b.properties["to"], PropertyValue::Object(a.id));
    assert_eq!((b.x, b.y), (32.0, 8.0));
    let alone = import_ldtk("p.ldtk", project.as_bytes(), "A", &Files::new(), &options()).unwrap();
    let door = &alone.asset.map.object(1).unwrap().properties["to"];
    assert_eq!(*door, PropertyValue::Text("door-B".into()));
    let level = asset.map.object_named("B").unwrap();
    assert_eq!(
        (level.kind.as_str(), &level.properties["music"]),
        (WORLD_MAP_KIND, &PropertyValue::Text("B".into()))
    );
}

#[test]
fn ldtk_layouts_depths_and_worlds() {
    // A linear layout writes -1 for every position.
    let levels = [("A", -1, -1, 0, "B"), ("B", -1, -1, 0, "A")];
    for (layout, size, b) in [
        ("LinearHorizontal", (4, 1), (16.0, 0.0)),
        ("LinearVertical", (2, 2), (0.0, 8.0)),
    ] {
        let asset = join_ldtk(&ldtk(&levels, layout), None, &Files::new()).unwrap();
        let level = asset.map.object_named("B").unwrap();
        assert_eq!(((asset.width, asset.height), (level.x, level.y)), (size, b));
    }

    // Two depths over each other keep layers of their own, the deeper drawn first.
    let project = ldtk(&[("Up", 0, 0, 1, "Down"), ("Down", 0, 0, 0, "Up")], "Free");
    let asset = join_ldtk(&project, None, &Files::new()).unwrap();
    let depths: Vec<_> = asset
        .values
        .iter()
        .map(|v| v.properties.get("world_depth").cloned())
        .collect();
    assert_eq!(depths, [None, Some(PropertyValue::Int(1))]);
    assert_eq!(asset.map.layers.len(), 2);
    assert!(asset.map.layers[0].properties.is_empty());
    // At one depth they would fill the same cells.
    let err = join_ldtk(
        &project.replace(r#""worldDepth": 1"#, r#""worldDepth": 0"#),
        None,
        &Files::new(),
    );
    let err = err.unwrap_err();
    assert!(err.contains("Down") && err.contains("cell (0, 0)"), "{err}");

    // Several worlds in one project: the cook names one.
    let world = |name: &str, x: i64| {
        let one = ldtk(&[(name, x, 0, 0, name)], "Free");
        let levels = &one[one.find(r#""levels": ["#).unwrap()..one.len() - 1];
        format!(r#"{{"identifier": "{name}", "worldLayout": "Free", {levels}}}"#)
    };
    let both = ldtk(&[], "Free").replace(
        r#""worlds": []"#,
        &format!(
            r#""worlds": [{}, {}]"#,
            world("North", 0),
            world("South", 80)
        ),
    );
    let err = join_ldtk(&both, None, &Files::new()).unwrap_err();
    assert!(err.contains("North, South"), "{err}");
    let asset = join_ldtk(&both, Some("South"), &Files::new()).unwrap();
    assert_eq!(corner(&asset), (80, 0));
    assert!(join_ldtk(&both, Some("East"), &Files::new()).is_err());
}

#[test]
fn bad_worlds_are_refused_with_a_reason() {
    let mut files = two_sets();
    let map = tmx(2, 2, &[("g", "", vec![1; 4])], "");
    files.insert("w/m.tmx".into(), map.clone().into_bytes());
    files.insert(
        "w/wide.tsx".into(),
        set("wide").replace(r#"width="8""#, r#"width="16""#).into(),
    );
    let wide = map.replace(r#"tilewidth="8""#, r#"tilewidth="16""#);
    files.insert(
        "w/wide.tmx".into(),
        wide.replace("a.tsx", "wide.tsx")
            .replace(r#"<tileset firstgid="17" source="b.tsx"/>"#, "")
            .into(),
    );
    let two = |a: &str, x: i64| world_json(&[("m.tmx", 0, 0), (a, x, 0)]);
    let cases = [
        (two("m.tmx", 8), "already fills"),
        (two("gone.tmx", 16), "w/gone.tmx"),
        (two("wide.tmx", 16), "one grid"),
        (two("../../m.tmx", 16), "content root"),
        (two("m.ldtk", 16), "not a .tmx"),
        (two("m.tmx", 1 << 40), "pixels away"),
        (world_json(&[]), "no maps"),
        (
            r#"{"patterns": [{"regexp": "m(.*)", "multiplierX": 8}]}"#.to_string(),
            "patterns",
        ),
        (r#"{"type": "map"}"#.to_string(), "not a Tiled world"),
        ("{".to_string(), "JSON"),
    ];
    for (world, reason) in &cases {
        let err = join(world, &files, 1).unwrap_err().to_string();
        assert!(err.contains(reason), "{reason}: {err}");
    }
    let far = 40_000 * T;
    let sparse = world_json(&[("m.tmx", 0, 0), ("m.tmx", far, far)]);
    let err = join(&sparse, &files, 1).unwrap_err().to_string();
    assert!(err.contains("more than 1073741824"), "{err}");
    let far = 30_000 * T;
    let sparse = world_json(&[("m.tmx", 0, 0), ("m.tmx", far, far)]);
    // Kept whole, it would not fit.
    let err = join(&sparse, &files, u32::MAX).unwrap_err().to_string();
    assert!(err.contains("does not stream"), "{err}");
    let other = two("m.tmx", 16);
    let named = assemble_world(
        "w/all.world",
        other.as_bytes(),
        Some("x"),
        &files,
        &options(),
        &chunks(1),
    );
    assert!(named.is_err());
}

#[test]
fn a_world_names_the_maps_it_needs() {
    let world = world_json(&[("m.tmx", 0, 0), ("sub/n.tmj", 16, 0)]);
    let deps = dependencies(MapFormat::World, "w/all.world", world.as_bytes(), None).unwrap();
    assert_eq!(deps, ["w/m.tmx", "w/sub/n.tmj"]);
}
