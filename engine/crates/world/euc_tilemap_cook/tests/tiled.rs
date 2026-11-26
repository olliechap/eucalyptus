//! Tiled import (TILE-03). Every map here is written by hand in this file: a 4 × 2 map of
//! 8 px tiles with a set inside the map and one in its own `.tsx`, a group, an overhead layer
//! and one object of each kind.

use std::collections::BTreeMap;

use euc_tilemap::{
    DrawPass, ObjectShape, PixelRect, PropertyValue, TileMapAsset, EMPTY_TILE, FLIP_DIAGONAL,
    FLIP_X, FLIP_Y,
};
use euc_tilemap_cook::{dependencies, import_tiled, ImportOptions, Imported, MapFormat};

const TSX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tileset version="1.10" name="b" tilewidth="8" tileheight="8" spacing="2" margin="1" tilecount="4" columns="2">
 <image source="../art/b.png" width="20" height="20"/>
</tileset>"#;

const TSJ: &str = r#"{"type": "tileset", "name": "b", "tilewidth": 8, "tileheight": 8, "spacing": 2,
 "margin": 1, "tilecount": 4, "columns": 2, "image": "../art/b.png", "imagewidth": 20, "imageheight": 20}"#;

/// The map in TMX, its ground layer's data written as `data`.
fn tmx(data: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<map version="1.10" orientation="orthogonal" renderorder="right-down" width="4" height="2" tilewidth="8" tileheight="8" infinite="0" nextlayerid="9" nextobjectid="20">
 <properties>
  <property name="title" value="test map"/>
 </properties>
 <tileset firstgid="1" name="a" tilewidth="8" tileheight="8" tilecount="8" columns="4">
  <image source="../art/a.png" width="32" height="16"/>
  <tile id="1" type="wall">
   <properties><property name="deep" type="bool" value="true"/></properties>
  </tile>
  <tile id="2">
   <animation>
    <frame tileid="2" duration="100"/>
    <frame tileid="3" duration="200"/>
   </animation>
  </tile>
 </tileset>
 <tileset firstgid="9" source="b.tsx"/>
 <group id="7" name="g" offsetx="8" parallaxx="0.5">
  <properties><property name="zone" type="int" value="2"/></properties>
  <layer id="1" name="ground" width="4" height="2">
   {data}
  </layer>
 </group>
 <layer id="2" name="top" class="overhead" width="4" height="2" visible="0">
  <data encoding="csv">0,0,0,0,0,0,0,5</data>
 </layer>
 <objectgroup id="3" name="things" offsetx="1" offsety="2">
  <object id="1" name="w" type="wall" x="0" y="0" width="16" height="8"/>
  <object id="2" name="start" x="4" y="4"><point/></object>
  <object id="3" type="glass" x="0" y="0" rotation="90">
   <properties><property name="wall" type="bool" value="true"/><property name="next" type="object" value="2"/></properties>
   <polygon points="0,0 8,0 8,8"/>
  </object>
  <object id="4" x="0" y="0"><polyline points="0,0 4,4"/></object>
  <object id="5" x="0" y="0" width="8" height="4"><ellipse/></object>
  <object id="6" gid="2" x="0" y="16" width="8" height="8"/>
  <object id="7" x="0" y="0" width="8" height="8"><text>hello</text></object>
 </objectgroup>
 <imagelayer id="8" name="sky"><image source="sky.png"/></imagelayer>
</map>"#
    )
}

/// The same map in TMJ, its ground layer's data given as JSON fields.
fn tmj(data: &str) -> String {
    format!(
        r#"{{"type": "map", "version": "1.10", "orientation": "orthogonal", "renderorder": "right-down",
 "width": 4, "height": 2, "tilewidth": 8, "tileheight": 8, "infinite": false,
 "properties": [{{"name": "title", "type": "string", "value": "test map"}}],
 "tilesets": [
  {{"firstgid": 1, "name": "a", "tilewidth": 8, "tileheight": 8, "tilecount": 8, "columns": 4,
   "image": "../art/a.png", "imagewidth": 32, "imageheight": 16,
   "tiles": [
    {{"id": 1, "type": "wall", "properties": [{{"name": "deep", "type": "bool", "value": true}}]}},
    {{"id": 2, "animation": [{{"tileid": 2, "duration": 100}}, {{"tileid": 3, "duration": 200}}]}}
   ]}},
  {{"firstgid": 9, "source": "b.tsj"}}
 ],
 "layers": [
  {{"type": "group", "id": 7, "name": "g", "offsetx": 8, "parallaxx": 0.5, "visible": true,
   "properties": [{{"name": "zone", "type": "int", "value": 2}}],
   "layers": [{{"type": "tilelayer", "id": 1, "name": "ground", "width": 4, "height": 2, "visible": true, {data}}}]}},
  {{"type": "tilelayer", "id": 2, "name": "top", "class": "overhead", "width": 4, "height": 2,
   "visible": false, "data": [0, 0, 0, 0, 0, 0, 0, 5]}},
  {{"type": "objectgroup", "id": 3, "name": "things", "offsetx": 1, "offsety": 2, "visible": true, "objects": [
   {{"id": 1, "name": "w", "type": "wall", "x": 0, "y": 0, "width": 16, "height": 8, "rotation": 0, "visible": true}},
   {{"id": 2, "name": "start", "x": 4, "y": 4, "point": true}},
   {{"id": 3, "type": "glass", "x": 0, "y": 0, "rotation": 90,
    "properties": [{{"name": "wall", "type": "bool", "value": true}}, {{"name": "next", "type": "object", "value": 2}}],
    "polygon": [{{"x": 0, "y": 0}}, {{"x": 8, "y": 0}}, {{"x": 8, "y": 8}}]}},
   {{"id": 4, "x": 0, "y": 0, "polyline": [{{"x": 0, "y": 0}}, {{"x": 4, "y": 4}}]}},
   {{"id": 5, "x": 0, "y": 0, "width": 8, "height": 4, "ellipse": true}},
   {{"id": 6, "gid": 2, "x": 0, "y": 16, "width": 8, "height": 8}},
   {{"id": 7, "x": 0, "y": 0, "width": 8, "height": 8, "text": {{"text": "hello"}}}}
  ]}},
  {{"type": "imagelayer", "id": 8, "name": "sky", "image": "sky.png"}}
 ]}}"#
    )
}

/// The ground layer's gids: a and b tiles, one flipped on x, one turned (diagonal and y).
fn ground() -> [u32; 8] {
    [2, 3, 0, 9, 0x8000_0000 | 4, 0, 0, 0x6000_0000 | 10]
}

fn csv() -> String {
    let g = ground().map(|g| g.to_string()).join(",");
    format!(r#"<data encoding="csv">{g}</data>"#)
}

fn options() -> ImportOptions {
    let mut options = ImportOptions::default();
    options.tile_flags.insert("wall".into(), 1);
    options.tile_flags.insert("deep".into(), 4);
    options.solid.insert("wall".into());
    options.see_through.insert("glass".into());
    options.above.insert("overhead".into());
    options
}

fn files(set: &str, text: &str) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([(set.to_string(), text.as_bytes().to_vec())])
}

fn import_tmx(data: &str) -> Imported {
    let map = tmx(data);
    import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &options(),
    )
    .unwrap()
}

#[test]
fn a_tmx_map_imports_layers_sets_and_objects() {
    let Imported { asset, warnings } = import_tmx(&csv());
    assert_eq!((asset.tile_width, asset.width, asset.height), (8, 4, 2));
    assert_eq!(
        asset.properties["title"],
        PropertyValue::Text("test map".into())
    );

    // Sets: images resolved against the files that name them; flags from the game's marks.
    let [a, b] = &asset.tilesets[..] else {
        panic!("two sets")
    };
    assert_eq!(
        (a.image.as_str(), b.image.as_str()),
        ("art/a.png", "art/b.png")
    );
    assert_eq!((b.margin, b.spacing, b.columns, b.count), (1, 2, 2, 4));
    assert_eq!(a.flags, vec![0, 1 | 4]);
    assert_eq!(a.animations.len(), 1);

    // Layers: the ground uses both sets, so it is two layers; the overhead layer is above.
    let names: Vec<_> = asset
        .map
        .layers
        .iter()
        .map(|l| (l.name.as_str(), l.tileset, l.order, l.hidden))
        .collect();
    assert_eq!(
        names,
        [
            ("g/ground", 0, 0, false),
            ("g/ground", 1, 0, false),
            ("top", 0, 1, true)
        ]
    );
    let ground_a = &asset.map.layers[0];
    assert_eq!(ground_a.offset, (8, 0));
    assert_eq!(ground_a.parallax, (0.5, 1.0));
    assert_eq!(ground_a.properties["zone"], PropertyValue::Int(2));
    assert_eq!(
        ground_a.tiles.tiles,
        [1, 2, EMPTY_TILE, EMPTY_TILE, 3, EMPTY_TILE, EMPTY_TILE, EMPTY_TILE]
    );
    assert_eq!(ground_a.tiles.flip(0, 1), FLIP_X);
    let ground_b = &asset.map.layers[1];
    assert_eq!(ground_b.tiles.get(3, 0), Some(0));
    assert_eq!(
        (ground_b.tiles.get(3, 1), ground_b.tiles.flip(3, 1)),
        (Some(1), FLIP_Y | FLIP_DIAGONAL)
    );

    // Drawing with the sets: each tile comes from its own set.
    let draws = asset.map.visible_sets(
        &asset.tilesets,
        PixelRect::new(0, 0, 64, 16),
        (0, 0),
        0,
        DrawPass::Below,
        None,
    );
    assert_eq!(draws.len(), 5);
    assert_eq!(draws.iter().filter(|d| d.set == 1).count(), 2);

    // Objects: the text object is left out with a warning, the rest keep their ids.
    let things = &asset.map.objects[0];
    let ids: Vec<_> = things.objects.iter().map(|o| o.id).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6]);
    let wall = asset.map.object(1).unwrap();
    assert!(wall.solid && wall.blocks_rays);
    assert_eq!(
        (wall.x, wall.y),
        (1.0, 2.0),
        "the layer's offset moves its objects"
    );
    let glass = asset.map.object(3).unwrap();
    assert!(
        glass.solid && !glass.blocks_rays,
        "marked by a bool property and a class"
    );
    assert_eq!(glass.properties["next"], PropertyValue::Object(2));
    assert!((glass.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(
        !asset.map.object(2).unwrap().solid,
        "points are never solid"
    );
    assert!(matches!(
        asset.map.object(4).unwrap().shape,
        ObjectShape::Polyline { .. }
    ));
    assert!(matches!(
        asset.map.object(5).unwrap().shape,
        ObjectShape::Ellipse { .. }
    ));
    assert!(warnings.iter().any(|w| w.contains("text object 7")));
    assert!(warnings.iter().any(|w| w.contains("image layer")));
}

#[test]
fn tile_objects_move_their_anchor() {
    let asset = import_tmx(&csv()).asset;
    let tile = asset.map.object(6).unwrap();
    // Bottom-left (0, 16) plus the layer's offset (1, 2) becomes top-left (1, 10).
    assert_eq!((tile.x, tile.y), (1.0, 10.0));
    assert_eq!(
        tile.shape,
        ObjectShape::Tile {
            set: 0,
            tile: 1,
            flip: 0,
            width: 8.0,
            height: 8.0
        }
    );
    // Turned a quarter, the bottom-left anchor moves along the turned left edge.
    let map = tmx(&csv()).replace(
        r#"<object id="6" gid="2" x="0" y="16""#,
        r#"<object id="6" gid="2" x="0" y="16" rotation="90""#,
    );
    let turned = import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &options(),
    )
    .unwrap()
    .asset;
    let tile = turned.map.object(6).unwrap();
    assert!(
        (tile.x - 9.0).abs() < 1e-4 && (tile.y - 18.0).abs() < 1e-4,
        "{tile:?}"
    );
}

#[test]
fn tmj_and_tmx_of_the_same_map_give_the_same_asset() {
    let from_tmx = import_tmx(&csv());
    let data = format!("\"data\": [{}]", ground().map(|g| g.to_string()).join(", "));
    let map = tmj(&data);
    let from_tmj = import_tiled(
        "maps/m.tmj",
        map.as_bytes(),
        &files("maps/b.tsj", TSJ),
        &options(),
    )
    .unwrap();
    assert_eq!(from_tmj, from_tmx);
    assert_eq!(from_tmj.asset.to_ron(), from_tmx.asset.to_ron());
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(A[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn gzip(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(raw, 6));
    out.extend(crc32(raw).to_le_bytes());
    out.extend((raw.len() as u32).to_le_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn every_tile_encoding_gives_the_same_cells() {
    let expected = import_tmx(&csv()).asset;
    let raw: Vec<u8> = ground().iter().flat_map(|g| g.to_le_bytes()).collect();
    let mut zstd = Vec::new();
    euc_compress::compress_zstd(&raw, 3, None, &mut zstd).unwrap();
    let tiles: String = ground().map(|g| format!(r#"<tile gid="{g}"/>"#)).concat();
    let datas = [
        format!("<data>{tiles}</data>"),
        format!(r#"<data encoding="base64">{}</data>"#, b64(&raw)),
        format!(
            r#"<data encoding="base64" compression="zlib">{}</data>"#,
            b64(&miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6))
        ),
        format!(
            r#"<data encoding="base64" compression="gzip">{}</data>"#,
            b64(&gzip(&raw))
        ),
        format!(
            r#"<data encoding="base64" compression="zstd">{}</data>"#,
            b64(&zstd)
        ),
    ];
    for data in datas {
        assert_eq!(import_tmx(&data).asset, expected, "{data}");
    }
    // The JSON map's base64 data reads the same.
    let data = format!(
        "\"encoding\": \"base64\", \"compression\": \"zlib\", \"data\": \"{}\"",
        b64(&miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6))
    );
    let map = tmj(&data);
    let from_tmj = import_tiled(
        "maps/m.tmj",
        map.as_bytes(),
        &files("maps/b.tsj", TSJ),
        &options(),
    )
    .unwrap();
    assert_eq!(from_tmj.asset, expected);
    // Data that decodes to the wrong size is refused.
    let short = format!(r#"<data encoding="base64">{}</data>"#, b64(&raw[..28]));
    let map = tmx(&short);
    assert!(import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &options()
    )
    .is_err());
}

#[test]
fn flip_bits_become_flips() {
    let asset = import_tmx(&csv()).asset;
    let layer = &asset.map.layers[1];
    let draws = layer
        .tiles
        .visible(&asset.tilesets[1], PixelRect::new(0, 0, 32, 16), (0, 0), 0);
    assert_eq!(
        draws.iter().map(|d| d.flip).collect::<Vec<_>>(),
        [0, FLIP_Y | FLIP_DIAGONAL]
    );
}

#[test]
fn a_layer_using_two_sets_is_split() {
    let asset = import_tmx(&csv()).asset;
    let parts: Vec<_> = asset
        .map
        .layers
        .iter()
        .filter(|l| l.name == "g/ground")
        .collect();
    assert_eq!(parts.len(), 2);
    // Every cell is in exactly one of the two.
    for i in 0..8 {
        let filled = parts
            .iter()
            .filter(|l| l.tiles.tiles[i] != EMPTY_TILE)
            .count();
        assert_eq!(filled, usize::from(ground()[i] != 0));
    }
}

#[test]
fn groups_flatten_offsets_and_parallax() {
    let map = tmx(&csv())
        .replace(
            r#"<layer id="1" name="ground" width="4" height="2">"#,
            r#"<group id="9" name="inner" offsetx="-4" offsety="3" parallaxx="0.5" visible="0">
           <properties><property name="zone" type="int" value="3"/></properties>
           <layer id="1" name="ground" width="4" height="2">"#,
        )
        .replace("</layer>\n </group>", "</layer></group>\n </group>");
    let asset = import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &options(),
    )
    .unwrap()
    .asset;
    let ground = &asset.map.layers[0];
    assert_eq!(ground.name, "g/inner/ground");
    assert_eq!(ground.offset, (4, 3));
    assert_eq!(ground.parallax, (0.25, 1.0));
    assert!(ground.hidden);
    assert_eq!(
        ground.properties["zone"],
        PropertyValue::Int(3),
        "the inner group wins"
    );
}

#[test]
fn infinite_maps_keep_their_chunk_bounds() {
    let map = r#"<map orientation="orthogonal" width="4" height="2" tilewidth="8" tileheight="8" infinite="1">
 <tileset firstgid="1" name="a" tilewidth="8" tileheight="8" tilecount="4" columns="2"><image source="a.png"/></tileset>
 <layer id="1" name="endless" width="4" height="2">
  <data encoding="csv">
   <chunk x="-2" y="0" width="2" height="1">1,2</chunk>
   <chunk x="2" y="1" width="2" height="1">0,3</chunk>
  </data>
 </layer>
</map>"#;
    let asset = import_tiled(
        "m.tmx",
        map.as_bytes(),
        &BTreeMap::new(),
        &ImportOptions::default(),
    )
    .unwrap()
    .asset;
    let layer = &asset.map.layers[0];
    assert_eq!(
        layer.offset,
        (-16, 0),
        "the left chunk starts two cells left of the origin"
    );
    assert_eq!((layer.tiles.width, layer.tiles.height), (6, 2));
    assert_eq!((asset.width, asset.height), (6, 2));
    assert_eq!(layer.tiles.get(0, 0), Some(0));
    assert_eq!(layer.tiles.get(5, 1), Some(2));
    assert_eq!(layer.tiles.get(4, 1), Some(EMPTY_TILE));
}

#[test]
fn external_tile_sets_are_read_and_paths_resolved() {
    let map = tmx(&csv());
    assert_eq!(
        dependencies(MapFormat::Tmx, "maps/m.tmx", map.as_bytes(), None).unwrap(),
        ["maps/b.tsx"]
    );
    let err = import_tiled("maps/m.tmx", map.as_bytes(), &BTreeMap::new(), &options()).unwrap_err();
    assert!(err.message.contains("maps/b.tsx"), "{err}");
    let escaping = map.replace("../art/a.png", "../../a.png");
    assert!(import_tiled(
        "maps/m.tmx",
        escaping.as_bytes(),
        &files("maps/b.tsx", TSX),
        &options()
    )
    .is_err());
}

#[test]
fn animations_convert_to_ticks() {
    let asset = import_tmx(&csv()).asset;
    let anim = &asset.tilesets[0].animations[0];
    // 100 ms and 200 ms at 60 Hz are 6 and 12 ticks: frames of 6 ticks, the second twice.
    assert_eq!(
        (anim.tile, anim.ticks_per_frame, anim.frames.clone()),
        (2, 6, vec![2, 3, 3])
    );
    let mut slow = options();
    slow.tick_hz = 10;
    let map = tmx(&csv());
    let asset = import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &slow,
    )
    .unwrap()
    .asset;
    assert_eq!(asset.tilesets[0].animations[0].ticks_per_frame, 1);
}

#[test]
fn marks_set_flags_solids_and_above_layers() {
    let map = tmx(&csv());
    let none = import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &ImportOptions::default(),
    )
    .unwrap()
    .asset;
    assert!(none.tilesets[0].flags.is_empty());
    assert!(none.map.layers.iter().all(|l| l.order == 0));
    assert!(none.map.objects[0].objects.iter().all(|o| !o.solid));
    // A layer's name is a mark too.
    let mut by_name = ImportOptions::default();
    by_name.above.insert("top".into());
    let asset = import_tiled(
        "maps/m.tmx",
        map.as_bytes(),
        &files("maps/b.tsx", TSX),
        &by_name,
    )
    .unwrap()
    .asset;
    assert_eq!(asset.map.layer("top").unwrap().order, 1);
}

#[test]
fn unsupported_maps_are_refused_with_a_reason() {
    let base = tmx(&csv());
    let cases = [
        (base.replace("orthogonal", "isometric"), "isometric"),
        (
            base.replace(
                r#"<object id="1" name="w""#,
                r#"<object id="1" template="t.tx" name="w""#,
            ),
            "template",
        ),
        (base.replace("2,3,0,9", "2,3,0,13"), "tile 13 is past the 4"),
        (
            base.replace("2,3,0,9", &format!("2,3,0,{}", 0x1000_0002u32)),
            "hexagonal",
        ),
        (
            base.replace(r#"<object id="2""#, r#"<object id="1""#),
            "used twice",
        ),
        (
            base.replace("<map ", "<mop ").replace("</map>", "</mop>"),
            "<mop>",
        ),
        (
            base.replace(
                r#"<image source="../art/a.png" width="32" height="16"/>"#,
                "",
            ),
            "image-collection",
        ),
    ];
    for (map, reason) in cases {
        let err = import_tiled(
            "maps/m.tmx",
            map.as_bytes(),
            &files("maps/b.tsx", TSX),
            &options(),
        )
        .unwrap_err();
        assert_eq!(err.path, "maps/m.tmx");
        assert!(err.message.contains(reason), "{reason}: {err}");
    }
}

#[test]
fn the_cooked_asset_reads_back() {
    let asset = import_tmx(&csv()).asset;
    assert_eq!(TileMapAsset::from_ron(&asset.to_ron()).unwrap(), asset);
}
