//! No input panics the import (TILE-03): seeded truncations, byte flips, insertions and
//! deletions over small hand-made files of every format, random bytes, and files that ask
//! for more than the limits allow.

use std::collections::BTreeMap;

use euc_tilemap_cook::{
    dependencies, import_ldtk, import_tiled, ldtk_levels, ImportOptions, MapFormat,
};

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

/// xorshift64*: seeded, so every run tries the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut out = base.to_vec();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(out.len());
        match rng.below(6) {
            0 => out.truncate(at),
            1 => {
                let i = at.min(out.len().saturating_sub(1));
                out[i] ^= 1 << rng.below(8);
            }
            2 => out.insert(at, b"<>{}[],\":=/&0129-. "[rng.below(19)]),
            3 => {
                let end = (at + rng.below(16)).min(out.len());
                out.drain(at..end);
            }
            4 => {
                let end = (at + rng.below(32)).min(out.len());
                let copy = out[at..end].to_vec();
                out.splice(at..at, copy);
            }
            _ => {
                if !out.is_empty() {
                    let i = rng.below(out.len());
                    out[i] = rng.next() as u8;
                }
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

fn options() -> ImportOptions {
    let mut options = ImportOptions::default();
    options.tile_flags.insert("wall".into(), 1);
    options.tile_flags.insert("Wall".into(), 2);
    options.solid.insert("wall".into());
    options.solid.insert("Solid".into());
    options
}

/// Runs every entry point over `bytes`; any result is fine, a panic is not.
fn try_all(bytes: &[u8], tsx: &[u8]) {
    let files = BTreeMap::from([("b.tsx".to_string(), tsx.to_vec())]);
    let options = options();
    let _ = import_tiled("m.tmx", bytes, &files, &options);
    let _ = import_tiled("m.tmj", bytes, &files, &options);
    let _ = dependencies(MapFormat::Tmx, "m.tmx", bytes, None);
    let _ = dependencies(MapFormat::Tmj, "m.tmj", bytes, None);
    let _ = dependencies(MapFormat::Ldtk, "m.ldtk", bytes, Some("L"));
    let _ = ldtk_levels(bytes);
    let _ = import_ldtk("m.ldtk", bytes, "L", &BTreeMap::new(), &options);
}

#[test]
fn the_fixtures_import() {
    let files = BTreeMap::from([("b.tsx".to_string(), TSX.as_bytes().to_vec())]);
    import_tiled("m.tmx", TMX.as_bytes(), &files, &options()).unwrap();
    import_tiled("m.tmj", TMJ.as_bytes(), &files, &options()).unwrap();
    import_ldtk("m.ldtk", LDTK.as_bytes(), "L", &BTreeMap::new(), &options()).unwrap();
}

#[test]
fn random_and_mutated_files_never_panic() {
    let mut rng = Rng(0x0074_696c_652d_3033);
    for base in [TMX, TMJ, LDTK] {
        for _ in 0..1500 {
            try_all(&mutate(&mut rng, base.as_bytes()), TSX.as_bytes());
        }
    }
    for _ in 0..1500 {
        try_all(TMX.as_bytes(), &mutate(&mut rng, TSX.as_bytes()));
    }
    for _ in 0..500 {
        let len = rng.below(256);
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        try_all(&bytes, &bytes);
    }
}

#[test]
fn sizes_past_the_limits_are_refused_before_allocating() {
    let files = BTreeMap::from([("b.tsx".to_string(), TSX.as_bytes().to_vec())]);
    let huge = TMX.replace(
        r#"name="m" width="2" height="2""#,
        r#"name="m" width="100000" height="100000""#,
    );
    let err = import_tiled("m.tmx", huge.as_bytes(), &files, &options()).unwrap_err();
    assert!(err.message.contains("more than"), "{err}");
    // TERR-30: a tile count past what a TileId names, with a flagged tile near its end,
    // would size the flag table at 16 GiB; it is refused before the table is reserved.
    let flags = TMJ
        .replace(r#""tilecount": 4"#, r#""tilecount": 4294967295"#)
        .replace(r#""tiles": [{"id": 0,"#, r#""tiles": [{"id": 4000000000,"#);
    let err = import_tiled("m.tmj", flags.as_bytes(), &files, &options()).unwrap_err();
    assert!(err.message.contains("more than a TileId holds"), "{err}");
    let chunks = TMJ.replace(r#""x": -16"#, r#""x": -2000000000"#);
    assert!(import_tiled("m.tmj", chunks.as_bytes(), &files, &options()).is_err());
    let cells = LDTK.replace(
        r#""__cWid": 2, "__cHei": 1, "__gridSize": 8, "__tilesetDefUid""#,
        r#""__cWid": 100000, "__cHei": 100000, "__gridSize": 8, "__tilesetDefUid""#,
    );
    assert!(import_ldtk(
        "m.ldtk",
        cells.as_bytes(),
        "L",
        &BTreeMap::new(),
        &options()
    )
    .is_err());
    // Five tiles stacked on one cell of a 4096 × 4096 layer would be five full layers.
    let stacked = format!(
        r#"{{"defs": {{"tilesets": [{{"uid": 1, "identifier": "T", "relPath": "t.png", "pxWid": 8,
         "pxHei": 8, "tileGridSize": 8}}]}}, "levels": [{{"identifier": "L", "pxWid": 32768,
         "pxHei": 32768, "layerInstances": [{{"__identifier": "A", "__type": "Tiles",
         "__cWid": 4096, "__cHei": 4096, "__gridSize": 8, "__tilesetDefUid": 1,
         "gridTiles": [{}]}}]}}]}}"#,
        [r#"{"px": [0, 0], "src": [0, 0], "t": 0}"#; 5].join(", ")
    );
    let err = import_ldtk(
        "m.ldtk",
        stacked.as_bytes(),
        "L",
        &BTreeMap::new(),
        &options(),
    )
    .unwrap_err();
    assert!(err.message.contains("more than"), "{err}");
    let deep = format!("{}{}", "{\"a\":[".repeat(200), "]}".repeat(200));
    let _ = import_ldtk("m.ldtk", deep.as_bytes(), "L", &BTreeMap::new(), &options());
    let deep = format!(
        "<map>{}{}</map>",
        "<group>".repeat(200),
        "</group>".repeat(200)
    );
    assert!(import_tiled("m.tmx", deep.as_bytes(), &files, &options()).is_err());
    let big = vec![b' '; euc_tilemap_cook::MAX_FILE_BYTES + 1];
    assert!(import_tiled("m.tmx", &big, &files, &options()).is_err());
}
