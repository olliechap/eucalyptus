//! LDtk import (TILE-03). The project is written by hand here: one 4 × 2 level of 8 px cells
//! with an entity layer, a tile layer with a stacked cell, and an IntGrid layer with auto-layer
//! tiles; a second level saved in its own `.ldtkl` file.

use std::collections::BTreeMap;

use euc_tilemap::{ObjectShape, PropertyValue, EMPTY_TILE, FLIP_X, FLIP_Y};
use euc_tilemap_cook::{
    dependencies, import_ldtk, ldtk_levels, ImportOptions, Imported, MapFormat,
};

fn level_layers() -> &'static str {
    r##"[
  {"__identifier": "Things", "__type": "Entities", "__cWid": 4, "__cHei": 2, "__gridSize": 8,
   "__pxTotalOffsetX": 0, "__pxTotalOffsetY": 0, "__tilesetDefUid": null, "visible": true,
   "intGridCsv": [], "autoLayerTiles": [], "gridTiles": [],
   "entityInstances": [
    {"__identifier": "Door", "__grid": [2, 1], "__pivot": [0.5, 1], "__tags": ["Solid"],
     "iid": "door-1", "width": 8, "height": 8, "px": [16, 8],
     "fieldInstances": [
      {"__identifier": "target", "__type": "EntityRef", "__value": {"entityIid": "key-1", "layerIid": "l", "levelIid": "v", "worldIid": "w"}},
      {"__identifier": "spots", "__type": "Array<Point>", "__value": [{"cx": 1, "cy": 0}, {"cx": 3, "cy": 1}]},
      {"__identifier": "open", "__type": "Bool", "__value": false},
      {"__identifier": "colour", "__type": "Color", "__value": "#FF0000"},
      {"__identifier": "unset", "__type": "Int", "__value": null}
     ]},
    {"__identifier": "Key", "__grid": [0, 0], "__pivot": [0, 0], "__tags": [],
     "iid": "key-1", "width": 4, "height": 4, "px": [4, 4],
     "fieldInstances": [
      {"__identifier": "far", "__type": "EntityRef", "__value": {"entityIid": "far-1", "layerIid": "l", "levelIid": "v2", "worldIid": "w"}}
     ]}
   ]},
  {"__identifier": "Detail", "__type": "Tiles", "__cWid": 4, "__cHei": 2, "__gridSize": 8,
   "__pxTotalOffsetX": 0, "__pxTotalOffsetY": 0, "__tilesetDefUid": 1, "visible": true,
   "intGridCsv": [], "autoLayerTiles": [], "entityInstances": [],
   "gridTiles": [
    {"px": [0, 0], "src": [1, 1], "f": 0, "t": 0},
    {"px": [0, 0], "src": [9, 1], "f": 1, "t": 1},
    {"px": [24, 8], "src": [17, 9], "f": 2},
    {"px": [3, 0], "src": [1, 1], "f": 0, "t": 0}
   ]},
  {"__identifier": "Collision", "__type": "IntGrid", "__cWid": 4, "__cHei": 2, "__gridSize": 8,
   "__pxTotalOffsetX": 0, "__pxTotalOffsetY": 4, "__tilesetDefUid": 1, "visible": false,
   "intGridCsv": [1, 1, 0, 0, 0, 2, 2, 0], "gridTiles": [], "entityInstances": [],
   "autoLayerTiles": [{"px": [8, 8], "src": [25, 1], "f": 3, "t": 3}]}
 ]"##
}

fn project() -> String {
    format!(
        r#"{{"jsonVersion": "1.5.3", "externalLevels": true, "worldLayout": "Free", "worlds": [],
 "defs": {{"layers": [], "entities": [], "enums": [], "levelFields": [],
  "tilesets": [
   {{"uid": 1, "identifier": "Tiles", "relPath": "../art/t.png", "pxWid": 34, "pxHei": 18,
    "tileGridSize": 8, "spacing": 0, "padding": 1,
    "enumTags": [{{"enumValueId": "Wall", "tileIds": [1, 3]}}, {{"enumValueId": "Water", "tileIds": [2]}}]}},
   {{"uid": 2, "identifier": "Unused", "relPath": "u.png", "pxWid": 8, "pxHei": 8, "tileGridSize": 8,
    "spacing": 0, "padding": 0, "enumTags": []}}
  ]}},
 "levels": [
  {{"identifier": "Start", "iid": "v", "uid": 0, "pxWid": 32, "pxHei": 16, "worldX": 0, "worldY": 0,
   "fieldInstances": [{{"__identifier": "music", "__type": "String", "__value": "calm"}}],
   "externalRelPath": null, "layerInstances": {}}},
  {{"identifier": "Other", "iid": "v2", "uid": 1, "pxWid": 8, "pxHei": 8, "worldX": 32, "worldY": 0,
   "fieldInstances": [], "externalRelPath": "w/Other.ldtkl", "layerInstances": null}}
 ]}}"#,
        level_layers()
    )
}

const OTHER: &str = r#"{"identifier": "Other", "iid": "v2", "uid": 1, "pxWid": 8, "pxHei": 8,
 "fieldInstances": [], "layerInstances": [
  {"__identifier": "Ground", "__type": "Tiles", "__cWid": 1, "__cHei": 1, "__gridSize": 8,
   "__pxTotalOffsetX": 0, "__pxTotalOffsetY": 0, "__tilesetDefUid": 1, "visible": true,
   "intGridCsv": [], "autoLayerTiles": [], "entityInstances": [],
   "gridTiles": [{"px": [0, 0], "src": [1, 9], "f": 0, "t": 4}]}
 ]}"#;

fn options() -> ImportOptions {
    let mut options = ImportOptions::default();
    options.tile_flags.insert("Wall".into(), 1);
    options.tile_flags.insert("Water".into(), 2);
    options.solid.insert("Solid".into());
    options.above.insert("Detail".into());
    options
}

fn start() -> Imported {
    import_ldtk(
        "maps/p.ldtk",
        project().as_bytes(),
        "Start",
        &BTreeMap::new(),
        &options(),
    )
    .unwrap()
}

#[test]
fn an_ldtk_level_imports_tiles_values_and_entities() {
    let project = project();
    assert_eq!(ldtk_levels(project.as_bytes()).unwrap(), ["Start", "Other"]);
    let Imported { asset, warnings } = start();
    assert_eq!((asset.tile_width, asset.width, asset.height), (8, 4, 2));
    assert_eq!(
        asset.properties["music"],
        PropertyValue::Text("calm".into())
    );

    // Only the set the level uses, with its padding as the margin and the game's enum flags.
    assert_eq!(asset.tilesets.len(), 1);
    let set = &asset.tilesets[0];
    assert_eq!(
        (set.image.as_str(), set.columns, set.count, set.margin),
        ("art/t.png", 4, 8, 1)
    );
    assert_eq!(set.flags, vec![0, 1, 2, 1]);

    // The IntGrid layer: values, its offset, hidden; and its auto tiles as a tile layer.
    let values = &asset.values[0];
    assert_eq!(
        (values.name.as_str(), values.offset, values.hidden),
        ("Collision", (0, 4), true)
    );
    assert_eq!(values.values, [1, 1, 0, 0, 0, 2, 2, 0]);
    assert_eq!(values.to_cell_grid().get(1, 1), Some(2));
    // Bottom first: the IntGrid's auto tiles, then Detail's two depths (marked above).
    let layers: Vec<_> = asset
        .map
        .layers
        .iter()
        .map(|l| (l.name.as_str(), l.order))
        .collect();
    assert_eq!(layers, [("Collision", 0), ("Detail", 1), ("Detail", 1)]);
    let auto = &asset.map.layers[0];
    assert_eq!(
        (auto.tiles.get(1, 1), auto.tiles.flip(1, 1)),
        (Some(3), FLIP_X | FLIP_Y)
    );
    assert!(auto.hidden);
    assert!(warnings.iter().any(|w| w.contains("1 tiles off the grid")));
}

#[test]
fn auto_layer_stacks_become_layers() {
    let asset = start().asset;
    let (low, high) = (&asset.map.layers[1].tiles, &asset.map.layers[2].tiles);
    assert_eq!(low.get(0, 0), Some(0));
    assert_eq!((high.get(0, 0), high.flip(0, 0)), (Some(1), FLIP_X));
    // A tile given by its source rectangle alone: column 2, row 1 of the set.
    assert_eq!((low.get(3, 1), low.flip(3, 1)), (Some(6), FLIP_Y));
    assert_eq!(high.get(3, 1), Some(EMPTY_TILE));
}

#[test]
fn entity_pivots_and_references() {
    let asset = start().asset;
    let door = asset.map.object(1).unwrap();
    assert_eq!((door.kind.as_str(), door.name.as_str()), ("Door", "door-1"));
    // The pivot is the bottom middle: the box's top-left is half a width left, a height up.
    assert_eq!((door.x, door.y), (12.0, 0.0));
    assert_eq!(
        door.shape,
        ObjectShape::Rect {
            width: 8.0,
            height: 8.0
        }
    );
    assert!(door.solid, "tagged Solid");
    assert_eq!(door.properties["target"], PropertyValue::Object(2));
    assert_eq!(door.properties["spots.1.x"], PropertyValue::Int(3));
    assert_eq!(door.properties["open"], PropertyValue::Bool(false));
    assert_eq!(
        door.properties["colour"],
        PropertyValue::Text("#FF0000".into())
    );
    assert!(!door.properties.contains_key("unset"));
    let key = asset.map.object_named("key-1").unwrap();
    assert_eq!(key.id, 2);
    assert!(!key.solid);
    assert_eq!(
        key.properties["far"],
        PropertyValue::Text("far-1".into()),
        "in another level"
    );
}

#[test]
fn external_levels_are_read() {
    let project = project();
    let deps = dependencies(
        MapFormat::Ldtk,
        "maps/p.ldtk",
        project.as_bytes(),
        Some("Other"),
    )
    .unwrap();
    assert_eq!(deps, ["maps/w/Other.ldtkl"]);
    assert!(dependencies(
        MapFormat::Ldtk,
        "maps/p.ldtk",
        project.as_bytes(),
        Some("Start")
    )
    .unwrap()
    .is_empty());
    let none = import_ldtk(
        "maps/p.ldtk",
        project.as_bytes(),
        "Other",
        &BTreeMap::new(),
        &options(),
    );
    assert!(none.unwrap_err().message.contains("maps/w/Other.ldtkl"));
    let files = BTreeMap::from([("maps/w/Other.ldtkl".to_string(), OTHER.as_bytes().to_vec())]);
    let asset = import_ldtk(
        "maps/p.ldtk",
        project.as_bytes(),
        "Other",
        &files,
        &options(),
    )
    .unwrap()
    .asset;
    assert_eq!(asset.map.layers[0].tiles.get(0, 0), Some(4));
    assert!(import_ldtk(
        "maps/p.ldtk",
        project.as_bytes(),
        "Nowhere",
        &files,
        &options()
    )
    .is_err());
}

#[test]
fn bad_levels_are_refused_with_a_reason() {
    let base = project();
    let cases = [
        (
            base.replace(
                r#""intGridCsv": [1, 1, 0, 0, 0, 2, 2, 0]"#,
                r#""intGridCsv": [1, 1]"#,
            ),
            "2 values",
        ),
        (
            base.replace(
                r#""intGridCsv": [1, 1, 0, 0, 0, 2, 2, 0]"#,
                r#""intGridCsv": [1, 1, 0, 0, 0, 2, 2, 300]"#,
            ),
            "not 0 to 255",
        ),
        (base.replace(r#""t": 3}"#, r#""t": 30}"#), "tile 30"),
        (
            base.replace(
                r#""__tilesetDefUid": 1, "visible": true"#,
                r#""__tilesetDefUid": 7, "visible": true"#,
            ),
            "not defined",
        ),
        (
            base.replace(
                r#""pxWid": 34, "pxHei": 18,
    "tileGridSize": 8"#,
                r#""pxWid": 66, "pxHei": 34,
    "tileGridSize": 16"#,
            ),
            "one grid",
        ),
        (
            base.replace(
                r#""relPath": "../art/t.png""#,
                r#""relPath": "../../t.png""#,
            ),
            "content root",
        ),
    ];
    for (project, reason) in cases {
        let err = import_ldtk(
            "maps/p.ldtk",
            project.as_bytes(),
            "Start",
            &BTreeMap::new(),
            &options(),
        )
        .unwrap_err();
        assert!(err.message.contains(reason), "{reason}: {err}");
    }
}
