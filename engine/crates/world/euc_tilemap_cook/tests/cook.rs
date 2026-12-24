//! The import as a cook step (TILE-03): cached, keyed on every file it reads, and the same
//! bytes when cooked twice.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_tilemap::{write_chunked, ChunkOptions, ChunkedMap, TileMapAsset};
use euc_tilemap_cook::{ImportOptions, MapCooker};

const MAP: &str = r#"<map orientation="orthogonal" width="2" height="1" tilewidth="8" tileheight="8">
 <tileset firstgid="1" source="t.tsx"/>
 <layer id="1" name="g" width="2" height="1"><data encoding="csv">1,2</data></layer>
 <imagelayer id="2" name="sky"/>
</map>"#;

const SET: &str = r#"<tileset name="t" tilewidth="8" tileheight="8" tilecount="2" columns="2">
 <image source="t.png"/>
</tileset>"#;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_tilemap_cook-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn runner(name: &str) -> (StepRunner, PathBuf) {
    let dir = scratch(name);
    let ddc = Arc::new(DerivedDataCache::open(&dir, 1 << 20).unwrap());
    (StepRunner::new(ddc).with_workers(4), dir)
}

/// Files by content path, counting reads.
struct Files {
    files: Mutex<BTreeMap<String, String>>,
}

impl Files {
    fn new() -> Self {
        let files = BTreeMap::from([
            ("maps/m.tmx".to_string(), MAP.to_string()),
            ("maps/t.tsx".to_string(), SET.to_string()),
        ]);
        Self {
            files: Mutex::new(files),
        }
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .map(|t| t.as_bytes().to_vec())
            .ok_or_else(|| format!("no file {path}"))
    }

    fn set(&self, path: &str, text: &str) {
        self.files.lock().unwrap().insert(path.into(), text.into());
    }
}

#[test]
fn the_cook_step_repeats_bytes_and_hits_the_cache() {
    let (runner, dir) = runner("repeat");
    let cooker = MapCooker::new(&runner);
    let files = Files::new();
    let read = |p: &str| files.read(p);
    let options = ImportOptions::default();
    let first = cooker.cook("maps/m.tmx", None, &options, &read).unwrap();
    assert!(!first.cache_hit);
    assert!(first.warnings.iter().any(|w| w.contains("image layer")));
    let asset = TileMapAsset::from_ron(std::str::from_utf8(&first.bytes).unwrap()).unwrap();
    assert_eq!(asset.tilesets[0].image, "maps/t.png");
    let again = cooker.cook("maps/m.tmx", None, &options, &read).unwrap();
    assert!(again.cache_hit);
    assert_eq!(again.bytes, first.bytes);
    assert_eq!(
        again.warnings, first.warnings,
        "warnings are kept with the output"
    );
    assert!(cooker
        .double_cook("maps/m.tmx", None, &options, &read)
        .unwrap());
    // Other options are another key.
    let flagged = ImportOptions {
        tick_hz: 30,
        ..ImportOptions::default()
    };
    assert!(
        !cooker
            .cook("maps/m.tmx", None, &flagged, &read)
            .unwrap()
            .cache_hit
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_changed_tile_set_misses_the_cache() {
    let (runner, dir) = runner("changed");
    let cooker = MapCooker::new(&runner);
    let files = Files::new();
    let read = |p: &str| files.read(p);
    let options = ImportOptions::default();
    let first = cooker.cook("maps/m.tmx", None, &options, &read).unwrap();
    files.set("maps/t.tsx", &SET.replace("t.png", "u.png"));
    let second = cooker.cook("maps/m.tmx", None, &options, &read).unwrap();
    assert!(!second.cache_hit);
    assert_ne!(second.bytes, first.bytes);
    // A missing file or a bad map is an error naming it.
    files.set("maps/t.tsx", "<tileset");
    let err = cooker
        .cook("maps/m.tmx", None, &options, &read)
        .unwrap_err();
    assert!(err.to_string().contains("maps/t.tsx"), "{err}");
    assert!(cooker.cook("maps/none.tmx", None, &options, &read).is_err());
    assert!(cooker.cook("maps/m.txt", None, &options, &read).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// A map big enough to stream: 40 x 30 cells, its ground a pattern with empty cells.
fn big_map() -> String {
    let cells: Vec<String> = (0..40 * 30)
        .map(|i| {
            if i % 7 == 0 {
                "0".into()
            } else {
                ((i % 2) + 1).to_string()
            }
        })
        .collect();
    format!(
        r#"<map orientation="orthogonal" width="40" height="30" tilewidth="8" tileheight="8">
 <tileset firstgid="1" source="t.tsx"/>
 <layer id="1" name="g" width="40" height="30"><data encoding="csv">{}</data></layer>
</map>"#,
        cells.join(",")
    )
}

fn chunk_options() -> ChunkOptions {
    ChunkOptions {
        chunk_cells: 16,
        min_layer_cells: 100,
    }
}

/// TILE-05: the chunked cook is a cached step of its own, and two cooks give the same bytes.
#[test]
fn chunked_cook_is_cached_and_double_cooks() {
    let (runner, dir) = runner("chunked");
    let cooker = MapCooker::new(&runner);
    let files = Files::new();
    files.set("maps/big.tmx", &big_map());
    let read = |p: &str| files.read(p);
    let options = ImportOptions::default();
    let chunks = chunk_options();
    let first = cooker
        .cook_chunked("maps/big.tmx", None, &options, &chunks, &read)
        .unwrap();
    assert!(!first.cache_hit);
    assert_eq!(&first.bytes[..4], b"MTCH");
    let again = cooker
        .cook_chunked("maps/big.tmx", None, &options, &chunks, &read)
        .unwrap();
    assert!(again.cache_hit);
    assert_eq!(again.bytes, first.bytes);
    assert!(cooker
        .double_cook_chunked("maps/big.tmx", None, &options, &chunks, &read)
        .unwrap());
    // Other chunk options are another key, and so is the plain import.
    let wider = ChunkOptions {
        chunk_cells: 32,
        ..chunks
    };
    let other = cooker
        .cook_chunked("maps/big.tmx", None, &options, &wider, &read)
        .unwrap();
    assert!(!other.cache_hit);
    assert_ne!(other.bytes, first.bytes);
    assert!(
        !cooker
            .cook("maps/big.tmx", None, &options, &read)
            .unwrap()
            .cache_hit
    );
    // Bad chunk options are an error naming the map.
    let bad = ChunkOptions {
        chunk_cells: 20,
        ..chunks
    };
    let err = cooker
        .cook_chunked("maps/big.tmx", None, &options, &bad, &read)
        .unwrap_err();
    assert!(err.to_string().contains("maps/big.tmx"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

/// TILE-05: the chunked cook's bytes are the import's map written in chunks, and they read
/// back to it.
#[test]
fn chunked_cook_equals_import_then_write_chunked() {
    let (runner, dir) = runner("chunked-equal");
    let cooker = MapCooker::new(&runner);
    let files = Files::new();
    files.set("maps/big.tmx", &big_map());
    let read = |p: &str| files.read(p);
    let options = ImportOptions::default();
    let chunks = chunk_options();
    let plain = cooker.cook("maps/big.tmx", None, &options, &read).unwrap();
    let asset = TileMapAsset::from_ron(std::str::from_utf8(&plain.bytes).unwrap()).unwrap();
    let chunked = cooker
        .cook_chunked("maps/big.tmx", None, &options, &chunks, &read)
        .unwrap();
    assert_eq!(chunked.bytes, write_chunked(&asset, &chunks).unwrap());
    assert_eq!(chunked.warnings, plain.warnings);
    assert_eq!(ChunkedMap::load_whole(&chunked.bytes).unwrap(), asset);
    assert_eq!(
        ChunkedMap::decode(&chunked.bytes)
            .unwrap()
            .streamed()
            .count(),
        1
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// TILE-18: the world cook is a cached step keyed on every map and tile set the world reads, and
/// two cooks give the same bytes.
#[test]
fn world_cook_is_cached_and_double_cooks() {
    let (runner, dir) = runner("world");
    let cooker = MapCooker::new(&runner);
    let files = Files::new();
    files.set(
        "maps/all.world",
        r#"{"maps": [{"fileName": "m.tmx", "x": 0, "y": 0}, {"fileName": "m.tmx", "x": 16, "y": 8}]}"#,
    );
    let read = |p: &str| files.read(p);
    let (options, chunks) = (ImportOptions::default(), chunk_options());
    let cook = || cooker.cook_world("maps/all.world", None, &options, &chunks, &read);
    let first = cook().unwrap();
    assert!(!first.cache_hit);
    assert!(first
        .warnings
        .iter()
        .any(|w| w.starts_with("maps/m.tmx: image layer")));
    let asset = ChunkedMap::load_whole(&first.bytes).unwrap();
    assert_eq!((asset.width, asset.height), (4, 2));
    let again = cook().unwrap();
    assert!(again.cache_hit);
    assert_eq!(
        (again.bytes, again.warnings),
        (first.bytes.clone(), first.warnings)
    );
    assert!(cooker
        .double_cook_world("maps/all.world", None, &options, &chunks, &read)
        .unwrap());
    // A map's tile set is two files away from the world, and still part of the key.
    files.set("maps/t.tsx", &SET.replace("t.png", "u.png"));
    let changed = cook().unwrap();
    assert!(!changed.cache_hit);
    assert_ne!(changed.bytes, first.bytes);
    // The map cooks take one map.
    for err in [
        cooker.cook("maps/all.world", None, &options, &read),
        cooker.cook_chunked("maps/all.world", None, &options, &chunks, &read),
    ] {
        assert!(err.unwrap_err().to_string().contains("cooks as a world"));
    }
    assert!(cooker
        .cook_world("maps/m.tmx", None, &options, &chunks, &read)
        .is_err());
    let _ = std::fs::remove_dir_all(dir);
}
