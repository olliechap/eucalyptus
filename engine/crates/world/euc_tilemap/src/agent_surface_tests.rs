//! Tests of the `tilemap_*` tools (TILE-04), through a registry as a host calls them.

use std::fs;
use std::path::{Path, PathBuf};

use euc_agent_surface::{contract_examples, CallContext, Grants, Permission, Registry, ToolError};
use serde_json::{json, Value};

use super::*;
use crate::chunked_tests::{options, test_map};
use crate::{write_chunked, TILE_CHUNKS_EXTENSION};
use crate::{MapLayer, TileLayer, TileSet, ValueLayer};

const MAP: &str = "content/maps/town.tilemap.ron";

/// A 4 by 3 map: a ground layer of tile 1, a decor layer of empty cells with one tile, and a
/// value layer.
fn town() -> TileMapAsset {
    let mut map = TileMapAsset::new(8, 8, 4, 3);
    map.tilesets
        .push(TileSet::new("town", "town.png", 8, 8, 4, 16));
    map.map
        .push(MapLayer::new("ground", TileLayer::filled(4, 3, 1), 0));
    let mut decor = TileLayer::filled(4, 3, EMPTY_TILE);
    decor.set(2, 1, 5);
    map.map.push(MapLayer::new("decor", decor, 1));
    map.values.push(ValueLayer {
        name: "walls".into(),
        width: 4,
        height: 3,
        cell_width: 8,
        cell_height: 8,
        offset: (0, 0),
        values: vec![0; 12],
        hidden: false,
        properties: Default::default(),
    });
    map.validate().unwrap();
    map
}

fn project(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("euc_tilemap_tools_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("content/maps/old")).unwrap();
    fs::write(root.join(MAP), town().to_ron()).unwrap();
    fs::write(
        root.join("content/maps/old/broken.tilemap.ron"),
        "(nonsense",
    )
    .unwrap();
    fs::write(root.join("content/maps/notes.ron"), "()").unwrap();
    root
}

fn registry(root: &Path, grants: Grants) -> Registry {
    let mut registry = Registry::new(grants);
    registry.register(TilemapSurface::new(root)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

fn on_disk(root: &Path) -> TileMapAsset {
    TileMapAsset::from_ron(&fs::read_to_string(root.join(MAP)).unwrap()).unwrap()
}

#[test]
fn every_tool_keeps_its_contract() {
    let surface = TilemapSurface::new(Path::new("."));
    let tools = surface.tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        [
            "tilemap_list",
            "tilemap_info",
            "tilemap_read",
            "tilemap_paint",
            "tilemap_validate"
        ]
    );
    for tool in &tools {
        let problems = euc_agent_surface::check_contract(tool);
        assert!(problems.is_empty(), "{}: {problems:?}", tool.name);
        assert!(!contract_examples(tool).is_empty(), "{}", tool.name);
        assert_eq!(
            tool.permission == Permission::AssetWrite,
            tool.name == "tilemap_paint",
            "{}",
            tool.name
        );
    }
}

#[test]
fn list_info_and_validate_read_the_project() {
    let root = project("list");
    let mut registry = registry(&root, Grants::read_only());
    let list = call(&mut registry, "tilemap_list", json!({})).unwrap();
    assert_eq!(list["total"], 2);
    // Sorted by path; a file that does not load says why, and other RON files are not maps.
    assert_eq!(
        list["maps"][0]["map"],
        "content/maps/old/broken.tilemap.ron"
    );
    assert!(list["maps"][0]["error"].is_string());
    assert_eq!(list["maps"][1]["map"], MAP);
    assert_eq!(list["maps"][1]["layers"], 2);
    assert_eq!(list["maps"][1]["value_layers"], 1);

    let info = call(&mut registry, "tilemap_info", json!({ "map": MAP })).unwrap();
    assert_eq!(info["tile_size"], json!([8, 8]));
    assert_eq!(info["tilesets"][0]["tiles"], 16);
    assert_eq!(info["layers"][0]["name"], "ground");
    assert_eq!(info["layers"][0]["filled_cells"], 12);
    assert_eq!(info["layers"][1]["filled_cells"], 1);
    assert_eq!(info["value_layers"][0]["name"], "walls");

    let ok = call(&mut registry, "tilemap_validate", json!({ "map": MAP })).unwrap();
    assert_eq!(ok["ok"], true);
    let bad = call(
        &mut registry,
        "tilemap_validate",
        json!({ "map": "content/maps/old/broken.tilemap.ron" }),
    )
    .unwrap();
    assert_eq!(bad["ok"], false);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn paths_stay_in_the_project_and_name_maps() {
    let root = project("paths");
    let mut registry = registry(&root, Grants::all());
    for map in [
        "../town.tilemap.ron",
        "/etc/passwd",
        "content/maps/notes.ron",
        "",
    ] {
        let err = call(&mut registry, "tilemap_info", json!({ "map": map })).unwrap_err();
        assert!(
            matches!(err, ToolError::InvalidInput { .. }),
            "{map}: {err:?}"
        );
    }
    let missing = call(
        &mut registry,
        "tilemap_info",
        json!({ "map": "content/maps/none.tilemap.ron" }),
    )
    .unwrap_err();
    assert!(matches!(missing, ToolError::NotFound { .. }));
    let layer = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "sky" }),
    )
    .unwrap_err();
    assert!(
        layer.to_string().contains("ground, decor, walls"),
        "{layer}"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn read_returns_rows_with_empty_cells_as_null() {
    let root = project("read");
    let mut registry = registry(&root, Grants::read_only());
    let all = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "decor" }),
    )
    .unwrap();
    assert_eq!(all["kind"], "tiles");
    assert_eq!(
        (all["width"].clone(), all["height"].clone()),
        (json!(4), json!(3))
    );
    assert_eq!(all["rows"][1], json!([null, null, 5, null]));
    assert!(all.get("flips").is_none());
    // A rectangle past the edge is clipped to the layer.
    let part = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "decor", "col": 2, "row": 1, "width": 10, "height": 10 }),
    )
    .unwrap();
    assert_eq!(part["width"], 2);
    assert_eq!(part["height"], 2);
    assert_eq!(part["rows"], json!([[5, null], [null, null]]));
    let values = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "walls", "row": 2 }),
    )
    .unwrap();
    assert_eq!(values["kind"], "values");
    assert_eq!(values["rows"], json!([[0, 0, 0, 0]]));
    let outside = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "walls", "col": 4 }),
    )
    .unwrap_err();
    assert!(matches!(outside, ToolError::InvalidInput { .. }));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_large_read_asks_for_a_rectangle() {
    let root = project("large");
    let mut map = town();
    map.width = 100;
    map.height = 100;
    map.map
        .push(MapLayer::new("big", TileLayer::filled(100, 100, 2), 2));
    fs::write(root.join(MAP), map.to_ron()).unwrap();
    let mut registry = registry(&root, Grants::read_only());
    let err = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "big" }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("10000 cells"), "{err}");
    let page = call(
        &mut registry,
        "tilemap_read",
        json!({ "map": MAP, "layer": "big", "width": 64, "height": 64 }),
    )
    .unwrap();
    assert_eq!(page["rows"].as_array().unwrap().len(), 64);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn paint_saves_the_map_and_painting_back_undoes_it() {
    let root = project("paint");
    let before = fs::read(root.join(MAP)).unwrap();
    let mut registry = registry(&root, Grants::all());
    let painted = call(
        &mut registry,
        "tilemap_paint",
        json!({
            "map": MAP,
            "layer": "decor",
            "cells": [
                { "col": 0, "row": 0, "tile": 7, "flip": 1 },
                { "col": 2, "row": 1, "tile": null },
                { "col": 3, "row": 2, "tile": null }
            ]
        }),
    )
    .unwrap();
    assert_eq!(painted["painted"], 3);
    // The last cell was empty already: it is painted but not changed.
    assert_eq!(painted["changed"], 2);
    assert_eq!(painted["written"], true);
    let map = on_disk(&root);
    let decor = &map.map.layer("decor").unwrap().tiles;
    assert_eq!(decor.get(0, 0), Some(7));
    assert_eq!(decor.flip(0, 0), 1);
    assert_eq!(decor.get(2, 1), Some(EMPTY_TILE));
    assert_eq!(
        painted["previous"],
        json!([
            { "col": 0, "row": 0, "tile": null, "flip": 0 },
            { "col": 2, "row": 1, "tile": 5, "flip": 0 }
        ])
    );
    let undo = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "decor", "cells": painted["previous"].clone() }),
    )
    .unwrap();
    assert_eq!(undo["changed"], 2);
    let mut back = on_disk(&root);
    // Painting a zero flip back leaves a flip table of zeros; the cells are the same.
    back.map.layers[1].tiles.flips.clear();
    assert_eq!(
        back,
        TileMapAsset::from_ron(std::str::from_utf8(&before).unwrap()).unwrap()
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn fill_paints_a_rectangle_and_value_layers_take_values() {
    let root = project("fill");
    let mut registry = registry(&root, Grants::all());
    let filled = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "fill": { "col": 1, "row": 1, "width": 2, "height": 2, "tile": 3 } }),
    )
    .unwrap();
    assert_eq!(filled["changed"], 4);
    let ground = on_disk(&root).map.layer("ground").unwrap().tiles.clone();
    assert_eq!(ground.tiles, [1, 1, 1, 1, 1, 3, 3, 1, 1, 3, 3, 1]);
    let walls = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "walls", "cells": [{ "col": 3, "row": 0, "tile": 2 }] }),
    )
    .unwrap();
    assert_eq!(walls["kind"], "values");
    assert_eq!(on_disk(&root).values[0].get(3, 0), Some(2));
    for (cell, needle) in [
        (json!({ "col": 0, "row": 0, "tile": 300 }), "0 to 255"),
        (
            json!({ "col": 0, "row": 0, "tile": 1, "flip": 1 }),
            "no flip",
        ),
        (json!({ "col": 0, "row": 0, "tile": null }), "0 to 255"),
    ] {
        let err = call(
            &mut registry,
            "tilemap_paint",
            json!({ "map": MAP, "layer": "walls", "cells": [cell] }),
        )
        .unwrap_err();
        assert!(err.to_string().contains(needle), "{err}");
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_bad_paint_leaves_the_file_as_it_was() {
    let root = project("bad");
    let before = fs::read(root.join(MAP)).unwrap();
    let mut registry = registry(&root, Grants::all());
    // Tile 16 is past the set's 16 tiles: the whole map is checked and nothing is written.
    let past = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "cells": [{ "col": 0, "row": 0, "tile": 16 }] }),
    )
    .unwrap_err();
    assert!(past.to_string().contains("not valid"), "{past}");
    let outside = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "cells": [{ "col": 4, "row": 0, "tile": 1 }] }),
    )
    .unwrap_err();
    assert!(outside.to_string().contains("outside"), "{outside}");
    let nothing = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground" }),
    )
    .unwrap_err();
    assert!(
        nothing.to_string().contains("nothing to paint"),
        "{nothing}"
    );
    let dry = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "cells": [{ "col": 0, "row": 0, "tile": 9 }], "dry_run": true }),
    )
    .unwrap();
    assert_eq!(
        (dry["changed"].clone(), dry["written"].clone()),
        (json!(1), json!(false))
    );
    let huge = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "fill": { "col": 0, "row": 0, "width": 1000, "height": 1000, "tile": 1 } }),
    )
    .unwrap_err();
    assert!(huge.to_string().contains("65536"), "{huge}");
    assert_eq!(fs::read(root.join(MAP)).unwrap(), before);
    // No temporary file is left beside the map.
    let names: Vec<String> = fs::read_dir(root.join("content/maps"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn painting_needs_asset_write() {
    let root = project("grant");
    let mut registry = registry(&root, Grants::read_only());
    let err = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "ground", "cells": [{ "col": 0, "row": 0, "tile": 2 }] }),
    )
    .unwrap_err();
    assert!(matches!(err, ToolError::PermissionDenied { .. }), "{err:?}");
    fs::remove_dir_all(&root).unwrap();
}

/// TILE-13: a FIFO named like a map is refused without blocking by every tool that reads a map.
#[cfg(unix)]
#[test]
fn a_fifo_map_is_refused_without_blocking() {
    fifo_is_refused(
        "fifo",
        "content/maps/pipe.tilemap.ron",
        "not a regular file",
    );
}

/// TILE-16: a chunked map is opened the same way.
#[cfg(unix)]
#[test]
fn a_fifo_chunked_map_is_refused_without_blocking() {
    fifo_is_refused("fifo-chunks", "content/maps/pipe.tilechunks", "not painted");
}

/// Every tool refuses the FIFO `fifo` within 10 s: the reading ones as not a regular file, and
/// painting with `paint_error`.
#[cfg(unix)]
fn fifo_is_refused(name: &str, fifo: &str, paint_error: &str) {
    let root = project(name);
    let made = std::process::Command::new("mkfifo")
        .arg(root.join(fifo))
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("mkfifo is not available; skipped");
        return;
    }
    let cases = [
        ("tilemap_info", json!({ "map": fifo })),
        ("tilemap_read", json!({ "map": fifo, "layer": "ground" })),
        (
            "tilemap_paint",
            json!({ "map": fifo, "layer": "ground", "cells": [{ "col": 0, "row": 0, "tile": 2 }] }),
        ),
        ("tilemap_validate", json!({ "map": fifo })),
    ];
    for (tool, args) in cases {
        let (tx, rx) = std::sync::mpsc::channel();
        let at = root.clone();
        std::thread::spawn(move || {
            let mut registry = registry(&at, Grants::all());
            let _ = tx.send(call(&mut registry, tool, args).map_err(|e| e.to_string()));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{tool} blocked on a FIFO"));
        let text = match got {
            Ok(value) => value.to_string(),
            Err(error) => error,
        };
        let want = if tool == "tilemap_paint" {
            paint_error
        } else {
            "not a regular file"
        };
        assert!(text.contains(want), "{tool}: {text}");
    }
    // The listing skips anything but regular files, so it never opens the FIFO.
    let mut registry = registry(&root, Grants::all());
    let list = call(&mut registry, "tilemap_list", json!({})).unwrap();
    assert!(!list.to_string().contains("pipe"), "{list}");
    fs::remove_dir_all(&root).unwrap();
}

/// TILE-13: a link planted at the temp name a paint writes through makes the paint fail, and
/// the link's target is left byte for byte.
#[cfg(unix)]
#[test]
fn a_link_at_the_temp_name_fails_the_paint_and_spares_its_target() {
    let root = project("temp-link");
    let outside = root.join("outside.txt");
    fs::write(&outside, b"keep me").unwrap();
    let temp = root.join(format!(
        "content/maps/.town.tilemap.ron.{}.tmp",
        std::process::id()
    ));
    std::os::unix::fs::symlink(&outside, &temp).unwrap();
    let before = fs::read(root.join(MAP)).unwrap();
    let mut registry = registry(&root, Grants::all());
    let err = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": MAP, "layer": "decor", "cells": [{ "col": 0, "row": 0, "tile": 7 }] }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("temp file"), "{err}");
    assert_eq!(fs::read(&outside).unwrap(), b"keep me");
    assert_eq!(fs::read(root.join(MAP)).unwrap(), before);
    // The planted link is not removed either: it was never this paint's file.
    assert!(fs::symlink_metadata(&temp)
        .unwrap()
        .file_type()
        .is_symlink());
    fs::remove_dir_all(&root).unwrap();
}

const CHUNKED: &str = "content/maps/world.tilechunks";
const WHOLE: &str = "content/maps/world.tilemap.ron";

/// A project holding one 75 by 50 map both ways: whole, and cut into 16-cell chunks.
fn chunked_project(name: &str) -> (PathBuf, TileMapAsset, Vec<u8>) {
    let root = project(name);
    let asset = test_map(75, 50, 16);
    let bytes = write_chunked(&asset, &options(16)).unwrap();
    fs::write(root.join(CHUNKED), &bytes).unwrap();
    fs::write(root.join(WHOLE), asset.to_ron()).unwrap();
    (root, asset, bytes)
}

#[test]
fn chunked_maps_are_listed_described_and_validated() {
    assert_eq!(CHUNKED_MAP_SUFFIX, format!(".{TILE_CHUNKS_EXTENSION}"));
    let (root, asset, bytes) = chunked_project("chunked-info");
    let mut registry = registry(&root, Grants::read_only());
    let list = call(&mut registry, "tilemap_list", json!({})).unwrap();
    assert_eq!(list["total"], 4);
    let entry = |map: &str| {
        let maps = list["maps"].as_array().unwrap();
        maps.iter().find(|m| m["map"] == map).unwrap().clone()
    };
    let mut chunked = entry(CHUNKED);
    assert_eq!(chunked["streamed_layers"], 3);
    chunked.as_object_mut().unwrap().remove("streamed_layers");
    chunked["map"] = json!(WHOLE);
    assert_eq!(chunked, entry(WHOLE), "the rest as the whole map lists");

    let info = call(&mut registry, "tilemap_info", json!({ "map": CHUNKED })).unwrap();
    let whole = call(&mut registry, "tilemap_info", json!({ "map": WHOLE })).unwrap();
    assert_eq!(info["chunk_cells"], 16);
    assert!(whole.get("chunk_cells").is_none());
    for same in ["version", "tilesets", "object_layers", "properties"] {
        assert_eq!(info[same], whole[same], "{same}");
    }
    let decoded = ChunkedMap::decode(&bytes).unwrap();
    let mut data = 0;
    for (kind, layers) in [("layers", 4), ("value_layers", 1)] {
        assert_eq!(info[kind].as_array().unwrap().len(), layers);
        for i in 0..layers {
            let (got, want) = (&info[kind][i], &whole[kind][i]);
            assert_eq!((&got["name"], &got["size"]), (&want["name"], &want["size"]));
            // A layer with cells of its own is described as before.
            let Some(streamed) = got.get("streamed") else {
                assert_eq!(got, want);
                continue;
            };
            assert!(got.get("filled_cells").is_none(), "nothing counted them");
            assert_eq!(got["flipped"], want["flipped"]);
            assert_eq!(streamed["chunks"], json!([5, 4]));
            data += streamed["bytes"].as_u64().unwrap();
        }
    }
    let prefix = ChunkedMap::prefix_len(&bytes).unwrap();
    assert_eq!(data, bytes.len() as u64 - prefix, "every chunk is counted");
    assert_eq!(decoded.data_end(), bytes.len() as u64);
    // The ground's 40 by 40 hole leaves its first 2 by 2 chunks with no bytes.
    let ground = info["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "ground")
        .unwrap();
    assert_eq!(ground["streamed"]["stored_chunks"], 5 * 4 - 4);

    let ok = call(&mut registry, "tilemap_validate", json!({ "map": CHUNKED })).unwrap();
    assert_eq!(ok, json!({ "map": CHUNKED, "ok": true }));
    assert_eq!(asset.map.layers.len(), 4);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn chunked_reads_equal_reads_of_the_whole_map() {
    use euc_math::{Rng, StreamId};
    let (root, asset, _) = chunked_project("chunked-read");
    let mut registry = registry(&root, Grants::read_only());
    let mut names: Vec<&str> = asset.map.layers.iter().map(|l| l.name.as_str()).collect();
    names.push("walls");
    let mut rng = Rng::stream(16, StreamId::from_name("chunked_reads"));
    let mut flipped = 0;
    for name in names {
        let (w, h) = if name == "small" { (4, 4) } else { (75, 50) };
        for n in 0..12 {
            // The whole layer first, then rectangles that cross chunk and layer edges.
            let mut args = json!({ "layer": name });
            if n > 0 {
                args["col"] = json!(rng.range_u32(0..w));
                args["row"] = json!(rng.range_u32(0..h));
                args["width"] = json!(rng.range_u32(1..60));
                args["height"] = json!(rng.range_u32(1..60));
            }
            let mut read = |map: &str| {
                args["map"] = json!(map);
                let mut out = call(&mut registry, "tilemap_read", args.clone()).unwrap();
                out.as_object_mut().unwrap().remove("map");
                out
            };
            let (chunked, whole) = (read(CHUNKED), read(WHOLE));
            assert_eq!(chunked, whole, "{name}: {args}");
            flipped += u32::from(chunked.get("flips").is_some());
        }
    }
    assert!(flipped > 0, "some rectangles hold flips");
    // The same refusals too.
    for (args, needle) in [
        (json!({ "map": CHUNKED, "layer": "sky" }), "ground"),
        (
            json!({ "map": CHUNKED, "layer": "ground", "col": 75 }),
            "outside",
        ),
    ] {
        let err = call(&mut registry, "tilemap_read", args).unwrap_err();
        assert!(err.to_string().contains(needle), "{err}");
    }
    fs::remove_dir_all(&root).unwrap();
}

/// A bad cell in one chunk is found by the read over it and by `tilemap_validate`; the meta,
/// and reads of other chunks, never touch it.
#[test]
fn a_chunked_read_reads_only_the_chunks_under_it() {
    let (root, _, mut bytes) = chunked_project("chunked-part");
    let map = ChunkedMap::decode(&bytes).unwrap();
    let layer = map
        .asset()
        .map
        .layers
        .iter()
        .position(|l| l.name == "ground")
        .unwrap();
    let key = ChunkKey {
        layer: LayerRef::Tile(layer as u16),
        chunk: (3, 2),
    };
    let (offset, len) = map.chunk_range(key).unwrap();
    assert!(len > 0);
    // Tile 64 is past the set's 64 tiles.
    bytes[offset as usize..offset as usize + 2].copy_from_slice(&64u16.to_le_bytes());
    fs::write(root.join(CHUNKED), &bytes).unwrap();
    let mut registry = registry(&root, Grants::read_only());
    let mut read = |col: u32, row: u32| {
        call(
            &mut registry,
            "tilemap_read",
            json!({ "map": CHUNKED, "layer": "ground", "col": col, "row": row, "width": 16, "height": 16 }),
        )
    };
    read(32, 32).unwrap();
    read(48, 16).unwrap();
    let err = read(47, 31).unwrap_err();
    assert!(err.to_string().contains("tile 64"), "{err}");
    call(&mut registry, "tilemap_info", json!({ "map": CHUNKED })).unwrap();
    let bad = call(&mut registry, "tilemap_validate", json!({ "map": CHUNKED })).unwrap();
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().unwrap().contains("tile 64"), "{bad}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_chunked_map_is_not_painted() {
    let (root, _, bytes) = chunked_project("chunked-paint");
    let mut registry = registry(&root, Grants::all());
    let err = call(
        &mut registry,
        "tilemap_paint",
        json!({ "map": CHUNKED, "layer": "ground", "cells": [{ "col": 0, "row": 0, "tile": 1 }] }),
    )
    .unwrap_err();
    assert!(matches!(err, ToolError::InvalidInput { .. }), "{err:?}");
    assert!(err.to_string().contains("not painted"), "{err}");
    assert_eq!(fs::read(root.join(CHUNKED)).unwrap(), bytes);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn damaged_chunked_maps_are_refused_by_every_reading_tool() {
    let (root, _, bytes) = chunked_project("chunked-bad");
    let mut registry = registry(&root, Grants::read_only());
    let mut newer = bytes.clone();
    newer[4] = 2;
    // A meta length the file does not have, refused before it is allocated.
    let mut long = bytes.clone();
    long[8..12].copy_from_slice(&(60u32 << 20).to_le_bytes());
    let cases = [
        (Vec::new(), "shorter"),
        (bytes[..20].to_vec(), "shorter"),
        (b"(version: 1)".repeat(4), "MTCH"),
        (newer, "newer"),
        (long, "shorter"),
        (bytes[..bytes.len() - 1].to_vec(), "past the file"),
    ];
    for (damaged, needle) in cases {
        fs::write(root.join(CHUNKED), &damaged).unwrap();
        for (tool, args) in [
            ("tilemap_info", json!({ "map": CHUNKED })),
            ("tilemap_read", json!({ "map": CHUNKED, "layer": "small" })),
        ] {
            let err = call(&mut registry, tool, args).unwrap_err();
            assert!(err.to_string().contains(needle), "{tool} {needle}: {err}");
        }
        let said = call(&mut registry, "tilemap_validate", json!({ "map": CHUNKED })).unwrap();
        assert_eq!(said["ok"], false);
        assert!(said["error"].as_str().unwrap().contains(needle), "{said}");
        let list = call(&mut registry, "tilemap_list", json!({})).unwrap();
        let maps = list["maps"].as_array().unwrap();
        let entry = maps.iter().find(|m| m["map"] == CHUNKED).unwrap();
        assert!(entry["error"].as_str().unwrap().contains(needle), "{entry}");
    }
    fs::remove_dir_all(&root).unwrap();
}
