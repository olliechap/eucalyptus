//! Tests of what TILE-03 added for imported maps: empty cells, flips, spaced sheets, several
//! tile sets, layer offsets and hidden layers, the new object shapes and the cooked asset.

use std::collections::BTreeMap;

use euc_math::Vec2;

use crate::*;

fn sheet(name: &str) -> TileSet {
    TileSet::new(name, format!("{name}.png"), 8, 8, 4, 8)
}

#[test]
fn empty_cells_draw_nothing() {
    let layer = TileLayer::new(3, 1, vec![1, EMPTY_TILE, 2]).unwrap();
    let seen = layer.visible(&sheet("a"), PixelRect::new(0, 0, 24, 8), (0, 0), 0);
    assert_eq!(seen.iter().map(|d| d.col).collect::<Vec<_>>(), [0, 2]);
    let mut too_many = sheet("a");
    too_many.count = u32::from(EMPTY_TILE) + 1;
    too_many.columns = 256;
    assert!(too_many.validate().is_err());
    too_many.count = u32::from(EMPTY_TILE);
    assert!(too_many.validate().is_ok());
}

#[test]
fn flips_reach_the_draws() {
    let mut layer = TileLayer::filled(2, 1, 1);
    assert!(layer.flips.is_empty());
    assert!(layer.set_flip(1, 0, 0));
    assert!(
        layer.flips.is_empty(),
        "a zero flip keeps the layer unflipped"
    );
    assert!(layer.set_flip(1, 0, FLIP_X | FLIP_DIAGONAL));
    assert!(!layer.set_flip(2, 0, FLIP_Y));
    assert_eq!(layer.flip(1, 0), 5);
    assert_eq!(layer.flip(0, 0), 0);
    assert_eq!(layer.flip(-1, 0), 0);
    let seen = layer.visible(&sheet("a"), PixelRect::new(0, 0, 16, 8), (0, 0), 0);
    assert_eq!(seen.iter().map(|d| d.flip).collect::<Vec<_>>(), [0, 5]);
    layer.validate().unwrap();
    layer.flips.pop();
    assert!(layer.validate().is_err());
    layer.flips = vec![0, 8];
    assert!(layer.validate().is_err());
}

#[test]
fn margin_and_spacing_move_source_rects() {
    let mut set = sheet("a");
    assert_eq!(set.source_rect(5), Some([8, 8, 8, 8]));
    set.margin = 1;
    set.spacing = 2;
    // Column 1, row 1: one margin and one tile plus spacing in each direction.
    assert_eq!(set.source_rect(5), Some([11, 11, 8, 8]));
    assert_eq!(set.source_rect(0), Some([1, 1, 8, 8]));
}

#[test]
fn visible_sets_draws_each_layer_with_its_set() {
    let mut big = TileSet::new("b", "b.png", 16, 16, 1, 1);
    big.animations = Vec::new();
    let sets = [sheet("a"), big];
    let mut map = TileMap::new();
    map.push(MapLayer::new("one", TileLayer::filled(2, 1, 1), 0));
    let mut two = MapLayer::new("two", TileLayer::filled(1, 1, 0), 0);
    two.tileset = 1;
    map.push(two);
    let mut missing = MapLayer::new("missing", TileLayer::filled(1, 1, 0), 0);
    missing.tileset = 7;
    map.push(missing);
    let view = PixelRect::new(0, 0, 32, 32);
    let seen = map.visible_sets(&sets, view, (0, 0), 0, DrawPass::Below, None);
    assert_eq!(
        seen.iter().map(|d| (d.set, d.col, d.x)).collect::<Vec<_>>(),
        [(0, 0, 0), (0, 1, 8), (1, 0, 0)]
    );
    // With one set every layer draws with it, as before, as set 0.
    let one = map.visible(&sets[0], view, (0, 0), 0, DrawPass::Below, None);
    assert_eq!(one.len(), 4);
    assert!(one.iter().all(|d| d.set == 0));
}

#[test]
fn layer_offsets_and_hidden_layers() {
    let mut map = TileMap::new();
    let mut moved = MapLayer::new("moved", TileLayer::filled(1, 1, 1), 0);
    moved.offset = (4, -8);
    map.push(moved);
    let mut hidden = MapLayer::new("hidden", TileLayer::filled(1, 1, 2), 0);
    hidden.hidden = true;
    map.push(hidden);
    let seen = map.visible(
        &sheet("a"),
        PixelRect::new(0, -8, 16, 16),
        (0, 0),
        0,
        DrawPass::Below,
        None,
    );
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].tile, seen[0].x, seen[0].y), (1, 4, 0));
}

#[test]
fn ellipses_polylines_and_tile_objects() {
    let ellipse = MapObject::new(
        1,
        "",
        10.0,
        10.0,
        ObjectShape::Ellipse {
            width: 20.0,
            height: 10.0,
        },
    );
    ellipse.validate().unwrap();
    assert!(ellipse.contains((20.0, 15.0)));
    assert!(ellipse.contains((29.9, 15.0)));
    assert!(
        !ellipse.contains((11.0, 11.0)),
        "the box's corner is outside the ellipse"
    );
    assert_eq!(ellipse.outline().len(), 16);
    assert_eq!(ellipse.bounds(), [10.0, 10.0, 30.0, 20.0]);

    let line = MapObject::new(
        2,
        "",
        0.0,
        0.0,
        ObjectShape::Polyline {
            points: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)],
        },
    );
    line.validate().unwrap();
    assert!(!line.contains((5.0, 0.0)));
    let mut solid_line = line.clone();
    solid_line.solid = true;
    assert!(solid_line.validate().is_err());
    let mut short = line.clone();
    short.shape = ObjectShape::Polyline {
        points: vec![(0.0, 0.0)],
    };
    assert!(short.validate().is_err());

    let tile = MapObject::new(
        3,
        "",
        0.0,
        0.0,
        ObjectShape::Tile {
            set: 0,
            tile: 2,
            flip: FLIP_Y,
            width: 8.0,
            height: 8.0,
        },
    );
    tile.validate().unwrap();
    assert!(tile.contains((4.0, 4.0)));
    let mut bad = tile.clone();
    bad.shape = ObjectShape::Tile {
        set: 0,
        tile: 2,
        flip: 9,
        width: 8.0,
        height: 8.0,
    };
    assert!(bad.validate().is_err());

    // Solid ellipses and tiles become blockers; the ellipse as convex pieces of its 16-gon.
    let mut layer = ObjectLayer::new("solids", 0);
    for mut object in [ellipse, tile] {
        object.solid = true;
        layer.objects.push(object);
    }
    layer.objects[1].x = 100.0;
    let mut map = TileMap::new();
    map.push_objects(layer);
    let mut world = CollisionWorld::new(CellClasses::new(), 1.0, (16, 16), 1);
    let place = ObjectPlacement::new(1.0, Vec2::ZERO);
    let made = map.add_solids(&mut world, place).unwrap();
    assert!(made.get(1).len() >= 2);
    assert_eq!(made.get(3).len(), 1);
}

fn asset() -> TileMapAsset {
    let mut asset = TileMapAsset::new(8, 8, 2, 1);
    asset.tilesets = vec![sheet("a"), sheet("b")];
    let mut ground = MapLayer::new(
        "ground",
        TileLayer::new(2, 1, vec![1, EMPTY_TILE]).unwrap(),
        0,
    );
    ground
        .properties
        .insert("depth".into(), PropertyValue::Float(0.5));
    asset.map.push(ground);
    let mut second = MapLayer::new("ground", TileLayer::filled(2, 1, EMPTY_TILE), 0);
    second.tileset = 1;
    second.tiles.set(1, 0, 7);
    second.tiles.set_flip(1, 0, FLIP_X);
    asset.map.push(second);
    let mut objects = ObjectLayer::new("things", 0);
    objects.hidden = true;
    objects.objects.push(MapObject::new(
        4,
        "marker",
        1.0,
        2.0,
        ObjectShape::Tile {
            set: 1,
            tile: 3,
            flip: 0,
            width: 8.0,
            height: 8.0,
        },
    ));
    asset.map.push_objects(objects);
    asset.values.push(ValueLayer {
        name: "walls".into(),
        width: 2,
        height: 1,
        cell_width: 8,
        cell_height: 8,
        offset: (0, 0),
        values: vec![0, 3],
        hidden: false,
        properties: BTreeMap::new(),
    });
    asset
        .properties
        .insert("title".into(), PropertyValue::Text("x".into()));
    asset
}

#[test]
fn a_map_asset_round_trips_and_validates() {
    let asset = asset();
    asset.validate().unwrap();
    let text = asset.to_ron();
    assert_eq!(TileMapAsset::from_ron(&text).unwrap(), asset);
    assert_eq!(asset.to_ron(), text, "the same map gives the same text");
    let grid = asset.values[0].to_cell_grid();
    assert_eq!((grid.get(0, 0), grid.get(1, 0)), (Some(0), Some(3)));

    let mut bad = asset.clone();
    bad.map.layers[1].tiles.set(0, 0, 8);
    assert!(bad.validate().is_err(), "a tile past its set");
    let mut bad = asset.clone();
    bad.map.layers[1].tileset = 2;
    assert!(bad.validate().is_err(), "a missing set");
    let mut bad = asset.clone();
    bad.tilesets[1].tile_width = 16;
    assert!(bad.validate().is_err(), "a set off the map's grid");
    let mut bad = asset.clone();
    bad.values[0].values.pop();
    assert!(bad.validate().is_err(), "a short value layer");
    let mut bad = asset.clone();
    bad.map.objects[0].objects[0].shape = ObjectShape::Tile {
        set: 5,
        tile: 0,
        flip: 0,
        width: 1.0,
        height: 1.0,
    };
    assert!(bad.validate().is_err(), "a tile object of a missing set");
    let mut bad = asset;
    bad.version = MAP_ASSET_VERSION + 1;
    assert!(bad.validate().is_err());
    assert!(TileMapAsset::from_ron("(nonsense").is_err());
}

#[test]
fn older_maps_and_sets_read_back() {
    // Written as TILE-02 wrote them: no flips, margin, spacing, set index, offset or hidden.
    let set: TileSet = ron::from_str(
        "(name: \"a\", image: \"a.png\", tile_width: 8, tile_height: 8, columns: 4, count: 8)",
    )
    .unwrap();
    assert_eq!((set.margin, set.spacing), (0, 0));
    let map: TileMap = ron::from_str(
        "(layers: [(name: \"g\", tiles: (width: 1, height: 1, tiles: [3]), order: 0, \
         parallax: (1.0, 1.0))], objects: [(name: \"o\", order: 0, objects: [])])",
    )
    .unwrap();
    let layer = &map.layers[0];
    assert_eq!(
        (layer.tileset, layer.offset, layer.hidden),
        (0, (0, 0), false)
    );
    assert!(layer.tiles.flips.is_empty() && layer.properties.is_empty());
    assert!(!map.objects[0].hidden);
    // And a layer with none of the new data writes none of it.
    let text = ron::to_string(&map).unwrap();
    for field in ["flips", "tileset", "offset", "hidden", "properties"] {
        assert!(!text.contains(field), "{field} in {text}");
    }
}
