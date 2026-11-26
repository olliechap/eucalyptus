//! The import as a cook step (TILE-03): cached, keyed on every file it reads, and the same
//! bytes when cooked twice.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_tilemap::TileMapAsset;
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
