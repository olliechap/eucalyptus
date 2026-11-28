//! TERR-20: source tiles on disk. A tile's files round-trip bit for bit and are the same bytes
//! every time; a document saves and opens to the same sources and cooks; a save writes only the
//! cells that changed; damaged files and folders are refused without panicking.
//!
//! TERR-31: a cell whose files do not match the hashes in its meta, as a save that stopped part
//! way leaves it, is refused as torn, naming the cell and the files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use euc_terrain::TerrainLayerId;
use euc_terrain_cook::forest::forest_document;
use euc_terrain_cook::{
    decode_source_tile, encode_source_tile, read_source_dir, source_cell_dir, write_source_dir,
    write_source_dir_in_content, BrushOp, BrushStroke, SourceLayer, SourceMeta, SourceSet,
    SourceTile, SourceTileFiles, StrokeSample, TerrainCookError, TerrainDocument, TerrainEdit,
    HEIGHT_FILE, HOLES_FILE, MAX_SOURCE_HEIGHT_M, META_FILE, WEIGHTS_FILE,
};
use euc_world::{CellId, GridDesc};

/// splitmix64, for test data.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A fresh, empty folder for one test.
fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_terrain_sources_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

/// A tile with awkward heights, `layers` layers of noisy weights and, if `holes`, some holes.
fn tile(resolution: u16, layers: u16, holes: bool, seed: u64) -> SourceTile {
    let n = usize::from(resolution);
    let mut rng = Mix(seed);
    let mut t = SourceTile::from_fn(cell(5, 9), resolution, |i, j| {
        (i as f32 * 0.37 - j as f32 * 1.13).sin() * 40.0 + 12.5
    });
    let specials = [
        -0.0,
        0.0,
        f32::MIN_POSITIVE / 4.0,
        -f32::MIN_POSITIVE,
        MAX_SOURCE_HEIGHT_M,
        -MAX_SOURCE_HEIGHT_M,
        1.0e-30,
        f32::EPSILON,
    ];
    for (at, h) in specials.into_iter().enumerate() {
        t.heights[at * 97] = h;
    }
    for id in 0..layers {
        t.layers.push(SourceLayer {
            id: TerrainLayerId(id * 3 + 1),
            weights: (0..n * n).map(|_| rng.next() as u8).collect(),
        });
    }
    if holes {
        t.holes = (0..(n - 1) * (n - 1))
            .map(|_| rng.next().is_multiple_of(7))
            .collect();
    }
    t
}

fn bits(heights: &[f32]) -> Vec<u32> {
    heights.iter().map(|h| h.to_bits()).collect()
}

/// `files` with the meta's file hashes set to the files' own, so a damaged file reaches the
/// decoder's check of it instead of the torn-save check (TERR-31).
fn restamp(files: &SourceTileFiles) -> SourceTileFiles {
    let hex = |bytes: &[u8]| blake3::hash(bytes).to_hex().to_string();
    let mut out = files.clone();
    out.meta = files
        .meta
        .lines()
        .map(|line| {
            if line.starts_with("    height_blake3: ") {
                format!("    height_blake3: \"{}\",", hex(&files.height))
            } else if line.starts_with("    weights_blake3: ") {
                format!("    weights_blake3: \"{}\",", hex(&files.weights))
            } else if line.starts_with("    holes_blake3: ") {
                match &files.holes {
                    Some(holes) => format!("    holes_blake3: Some(\"{}\"),", hex(holes)),
                    None => "    holes_blake3: None,".to_string(),
                }
            } else {
                line.to_string()
            }
        })
        .map(|line| line + "\n")
        .collect();
    out
}

fn hash_of(byte: char) -> Option<String> {
    Some(byte.to_string().repeat(64))
}

#[test]
fn a_tile_round_trips_bit_for_bit_and_encodes_to_the_same_bytes() {
    let meta = SourceMeta {
        procgen_source: Some("procgen/hills \"v2\" \\ ü".into()),
        last_stroke_hash: hash_of('a'),
    };
    for (resolution, layers, holes) in [(129, 0, false), (129, 3, true), (513, 2, true)] {
        let t = tile(
            resolution,
            layers,
            holes,
            u64::from(resolution) + u64::from(layers),
        );
        let files = encode_source_tile(&t, &meta).unwrap();
        assert_eq!(files, encode_source_tile(&t, &meta).unwrap());
        assert_eq!(files.holes.is_some(), holes);
        let (back, back_meta) = decode_source_tile(&files).unwrap();
        assert_eq!(bits(&back.heights), bits(&t.heights));
        assert_eq!(back, t);
        assert_eq!(back_meta, meta);
    }
    // Byte planes compress smooth ground well: under 60% of the raw floats for a hero tile.
    let smooth = SourceTile::from_fn(cell(1, 1), 513, |i, j| {
        (i as f32 * 0.01).sin() * 30.0 + j as f32 * 0.05
    });
    let files = encode_source_tile(&smooth, &SourceMeta::default()).unwrap();
    assert!(
        files.height.len() < 513 * 513 * 4 * 6 / 10,
        "{}",
        files.height.len()
    );
    assert!(
        files.meta.contains("procgen_source: None"),
        "{}",
        files.meta
    );
}

#[test]
fn a_tile_the_files_cannot_hold_is_refused() {
    let mut t = tile(129, 33, false, 1);
    match encode_source_tile(&t, &SourceMeta::default()) {
        Err(TerrainCookError::SourceFile { path, .. }) => assert_eq!(path, WEIGHTS_FILE),
        other => panic!("{other:?}"),
    }
    t.layers.truncate(1);
    for meta in [
        SourceMeta {
            procgen_source: Some("a\nb".into()),
            last_stroke_hash: None,
        },
        SourceMeta {
            procgen_source: Some("x".repeat(1025)),
            last_stroke_hash: None,
        },
        SourceMeta {
            procgen_source: None,
            last_stroke_hash: hash_of('G'),
        },
    ] {
        assert!(encode_source_tile(&t, &meta).is_err(), "{meta:?}");
    }
}

#[test]
fn damaged_files_are_refused_without_panicking() {
    let t = tile(129, 2, true, 7);
    let good = encode_source_tile(&t, &SourceMeta::default()).unwrap();
    // Each damaged file is re-hashed into the meta, so the check under test is reached.
    let refused = |files: &SourceTileFiles, want: &str| match decode_source_tile(&restamp(files)) {
        Err(TerrainCookError::SourceFile { path, reason }) => {
            assert_eq!(path, want, "{reason}");
            reason
        }
        other => panic!("{want}: {other:?}"),
    };
    assert_eq!(restamp(&good), good);

    // Every truncation of the start, then every seventh one, of each binary file.
    for which in 0..3 {
        let full = match which {
            0 => good.height.clone(),
            1 => good.weights.clone(),
            _ => good.holes.clone().unwrap(),
        };
        let name = [HEIGHT_FILE, WEIGHTS_FILE, HOLES_FILE][which];
        for len in (0..full.len().min(96)).chain((96..full.len()).step_by(7)) {
            let mut files = good.clone();
            let cut = full[..len].to_vec();
            match which {
                0 => files.height = cut,
                1 => files.weights = cut,
                _ => files.holes = Some(cut),
            }
            refused(&files, name);
        }
        // A byte more is refused too.
        let mut files = good.clone();
        let mut long = full.clone();
        long.push(0);
        match which {
            0 => files.height = long,
            1 => files.weights = long,
            _ => files.holes = Some(long),
        }
        refused(&files, name);
    }

    // Flipped bits anywhere: refused or decoded, never a panic.
    let mut rng = Mix(99);
    for _ in 0..3000 {
        let mut files = good.clone();
        let file = match rng.next() % 3 {
            0 => &mut files.height,
            1 => &mut files.weights,
            _ => files.holes.as_mut().unwrap(),
        };
        let at = (rng.next() % file.len() as u64) as usize;
        file[at] ^= 1 << (rng.next() % 8);
        // Unstamped, the flip is a torn file; stamped, the decoder still never panics.
        assert!(matches!(
            decode_source_tile(&files),
            Err(TerrainCookError::TornSource { ref files, .. }) if files.len() == 1
        ));
        let _ = decode_source_tile(&restamp(&files));
    }

    // Header fields.
    let mut files = good.clone();
    files.height[0] = b'X';
    assert!(refused(&files, HEIGHT_FILE).contains("not this kind"));
    let mut files = good.clone();
    files.weights[4] = 2;
    assert!(refused(&files, WEIGHTS_FILE).contains("version 2"));
    let mut files = good.clone();
    files.height[6..8].copy_from_slice(&257u16.to_le_bytes());
    assert!(refused(&files, HEIGHT_FILE).contains("129 or 513"));
    let mut files = good.clone();
    files.weights[8..10].copy_from_slice(&40u16.to_le_bytes());
    assert!(refused(&files, WEIGHTS_FILE).contains("40 layers"));

    // A raw length the tile does not have, and a block that claims more than its place.
    let mut files = good.clone();
    let raw_at = 8 + 2 + 2 * 2;
    files.weights[raw_at..raw_at + 4].copy_from_slice(&(u32::MAX).to_le_bytes());
    assert!(refused(&files, WEIGHTS_FILE).contains("raw length"));
    let mut big = Vec::new();
    euc_compress::compress_zstd(&vec![0u8; 129 * 129 * 4], 1, None, &mut big).unwrap();
    let mut files = good.clone();
    files.height.truncate(8);
    files
        .height
        .extend_from_slice(&(129u32 * 129 * 4).to_le_bytes());
    let blocks = (129u32 * 129 * 4).div_ceil(65536);
    files.height.extend_from_slice(&blocks.to_le_bytes());
    files
        .height
        .extend_from_slice(&(big.len() as u32).to_le_bytes());
    for _ in 1..blocks {
        files.height.extend_from_slice(&0u32.to_le_bytes());
    }
    files.height.extend_from_slice(&big);
    assert!(refused(&files, HEIGHT_FILE).contains("block's size"));

    // A meta that disagrees with the other files, or is not one.
    let swap = |from: &str, to: &str| {
        let mut files = good.clone();
        assert!(files.meta.contains(from), "{}", files.meta);
        files.meta = files.meta.replace(from, to);
        files
    };
    for (from, to) in [
        ("resolution: 129", "resolution: 513"),
        ("layers: [1, 4]", "layers: [1, 5]"),
        ("layers: [1, 4]", "layers: [1]"),
        ("version: 1", "version: 9"),
        ("last_stroke_hash: None", "last_stroke_hash: Some(\"abc\")"),
        ("procgen_source: None,", "procgen_source: None, colour: 3,"),
        ("cell: (x: 5, y: 9)", "cell: (x: 5)"),
    ] {
        refused(&swap(from, to), META_FILE);
    }
    let mut files = good.clone();
    files.meta = "(".repeat(70_000);
    assert!(refused(&files, META_FILE).contains("64 KiB"));
}

fn bump(x: f64, z: f64) -> TerrainEdit {
    TerrainEdit::Stroke(BrushStroke {
        op: BrushOp::Raise,
        samples: vec![StrokeSample {
            x,
            z,
            pressure: 1.0,
        }],
        radius_m: 6.0,
        falloff: 0.5,
        strength: 2.0,
    })
}

fn open(dir: &Path, like: &TerrainDocument) -> TerrainDocument {
    TerrainDocument::open(
        dir,
        *like.grid(),
        like.layers().to_vec(),
        like.splines().cloned().collect(),
        None,
    )
    .unwrap()
}

#[test]
fn a_document_saves_and_opens_to_the_same_sources_and_cooks() {
    let dir = scratch("document");
    let forest = forest_document(2);
    let doc = TerrainDocument::new(
        forest.sources().clone(),
        forest.layers().to_vec(),
        forest.splines().cloned().collect(),
        None,
    )
    .unwrap();
    let cells: Vec<CellId> = doc.sources().cells().collect();
    let report = doc.save(&dir).unwrap();
    assert_eq!(report.written, cells);
    assert_eq!(report.unchanged, 0);
    assert_eq!(doc.save(&dir).unwrap().written, Vec::<CellId>::new());

    let mut opened = open(&dir, &doc);
    for cell in &cells {
        assert_eq!(opened.sources().tile(*cell), doc.sources().tile(*cell));
        assert_eq!(opened.source_meta(*cell), Some(&SourceMeta::default()));
        assert!(dir.join(source_cell_dir(*cell)).join(META_FILE).exists());
    }
    assert_eq!(
        opened.cook_all_tiles().unwrap(),
        doc.cook_all_tiles().unwrap()
    );
    assert_eq!(opened.stroke_hash(), None);

    // A stroke in the middle of the first cell changes that cell alone; the save writes it alone
    // and stamps every cell's meta with the history's hash.
    let min = cells[0].bounds(doc.grid()).min.0;
    opened.apply(bump(min.x + 64.0, min.z + 64.0)).unwrap();
    let hash = opened.stroke_hash().unwrap();
    assert_eq!(hash.len(), 64);
    let report = opened.save(&dir).unwrap();
    assert_eq!(report.written, cells);
    let report = opened.save(&dir).unwrap();
    assert_eq!((report.written.len(), report.unchanged), (0, 4));
    let changed: Vec<CellId> = cells
        .iter()
        .copied()
        .filter(|c| opened.sources().tile(*c) != doc.sources().tile(*c))
        .collect();
    assert_eq!(changed, vec![cells[0]]);
    let height = |cell: CellId| std::fs::read(dir.join(source_cell_dir(cell)).join(HEIGHT_FILE));
    let reopened = open(&dir, &doc);
    for cell in &cells {
        assert_eq!(reopened.sources().tile(*cell), opened.sources().tile(*cell));
        assert_eq!(
            reopened
                .source_meta(*cell)
                .unwrap()
                .last_stroke_hash
                .as_deref(),
            Some(hash.as_str())
        );
    }
    let before: Vec<_> = cells.iter().map(|c| height(*c).unwrap()).collect();

    // A second stroke elsewhere in the same cell rewrites only that cell's heights; the
    // other cells' meta changes with the new hash, their heights do not.
    let mut edited = reopened;
    edited.apply(bump(min.x + 30.0, min.z + 90.0)).unwrap();
    edited.save(&dir).unwrap();
    let after: Vec<_> = cells.iter().map(|c| height(*c).unwrap()).collect();
    assert_ne!(before[0], after[0]);
    assert_eq!(before[1..], after[1..]);
    // The same history gives the same hash, and an emptied one none.
    assert_ne!(edited.stroke_hash().as_ref(), Some(&hash));
    edited.undo();
    assert_eq!(edited.stroke_hash(), None);
    let mut again = open(&dir, &doc);
    let mut first = doc.clone();
    first.apply(bump(min.x + 64.0, min.z + 64.0)).unwrap();
    again.apply(bump(min.x + 64.0, min.z + 64.0)).unwrap();
    assert_eq!(first.stroke_hash(), Some(hash.clone()));
    assert_eq!(again.stroke_hash(), Some(hash));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cells_procgen_source_is_kept_through_open_and_save() {
    let dir = scratch("procgen");
    let forest = forest_document(1);
    let only = forest.sources().cells().next().unwrap();
    let meta = BTreeMap::from([(
        only,
        SourceMeta {
            procgen_source: Some("hills.procgen".into()),
            last_stroke_hash: hash_of('3'),
        },
    )]);
    write_source_dir(&dir, forest.sources(), &meta).unwrap();
    let mut doc = open(&dir, &forest);
    assert_eq!(doc.source_meta(only), meta.get(&only));
    // No edits: the save keeps the opened hash.
    assert_eq!(doc.save(&dir).unwrap().written, Vec::<CellId>::new());
    let min = only.bounds(doc.grid()).min.0;
    doc.apply(bump(min.x + 50.0, min.z + 50.0)).unwrap();
    doc.save(&dir).unwrap();
    let (_, metas) = read_source_dir(&dir, *doc.grid()).unwrap();
    assert_eq!(
        metas[&only].procgen_source.as_deref(),
        Some("hills.procgen")
    );
    assert_eq!(metas[&only].last_stroke_hash, doc.stroke_hash());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn holes_files_come_and_go_with_the_holes() {
    let dir = scratch("holes");
    let grid = GridDesc::default();
    let forest = forest_document(1);
    let only = forest.sources().cells().next().unwrap();
    let mut t = forest.sources().tile(only).unwrap().clone();
    t.holes = vec![false; 128 * 128];
    t.holes[300] = true;
    let set = SourceSet::new(grid, vec![t.clone()]).unwrap();
    write_source_dir(&dir, &set, &BTreeMap::new()).unwrap();
    let holes = dir.join(source_cell_dir(only)).join(HOLES_FILE);
    assert!(holes.exists());
    assert_eq!(read_source_dir(&dir, grid).unwrap().0.tile(only), Some(&t));
    t.holes.clear();
    let set = SourceSet::new(grid, vec![t.clone()]).unwrap();
    assert_eq!(
        write_source_dir(&dir, &set, &BTreeMap::new())
            .unwrap()
            .written,
        vec![only]
    );
    assert!(!holes.exists());
    assert_eq!(read_source_dir(&dir, grid).unwrap().0.tile(only), Some(&t));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_source_folder_is_checked() {
    let grid = GridDesc::default();
    let forest = forest_document(1);
    let only = forest.sources().cells().next().unwrap();
    let folder = source_cell_dir(only);
    let fresh = |name: &str| {
        let dir = scratch(name);
        write_source_dir(&dir, forest.sources(), &BTreeMap::new()).unwrap();
        dir
    };
    let refused = |dir: &Path, want: &str| match read_source_dir(dir, grid) {
        Err(TerrainCookError::SourceFile { path, reason }) => {
            assert!(
                path.contains(want) || reason.contains(want),
                "{path}: {reason}"
            );
        }
        Err(other) => assert!(other.to_string().contains(want), "{other}"),
        Ok(_) => panic!("{want}: read"),
    };

    // Dot entries and loose files are skipped.
    let dir = fresh("skips");
    std::fs::create_dir_all(dir.join(".git/objects")).unwrap();
    std::fs::write(dir.join("README.md"), "terrain").unwrap();
    let (set, _) = read_source_dir(&dir, grid).unwrap();
    assert_eq!(set.tile(only), forest.sources().tile(only));

    // A folder that is not a cell.
    std::fs::create_dir_all(dir.join("hills")).unwrap();
    refused(&dir, "not named for a cell");
    let _ = std::fs::remove_dir_all(&dir);

    // A missing file.
    let dir = fresh("missing");
    std::fs::remove_file(dir.join(&folder).join(WEIGHTS_FILE)).unwrap();
    refused(&dir, WEIGHTS_FILE);
    let _ = std::fs::remove_dir_all(&dir);

    // A folder whose meta names another cell.
    let dir = fresh("moved");
    let other = CellId::new(0, only.x() + 1, only.y(), 0).unwrap();
    std::fs::rename(dir.join(&folder), dir.join(source_cell_dir(other))).unwrap();
    refused(&dir, "does not match its folder");
    let _ = std::fs::remove_dir_all(&dir);

    // A file larger than a tile's can be is refused before it is read.
    let dir = fresh("huge");
    std::fs::write(dir.join(&folder).join(HEIGHT_FILE), vec![0u8; 2 << 20]).unwrap();
    refused(&dir, "more than a tile's file can be");
    let _ = std::fs::remove_dir_all(&dir);

    // A cell outside the grid.
    let dir = fresh("outside");
    let far = CellId::new(0, CellId::MAX_COORD, 0, 0).unwrap();
    std::fs::rename(dir.join(&folder), dir.join(source_cell_dir(far))).unwrap();
    let meta = dir.join(source_cell_dir(far)).join(META_FILE);
    let text = std::fs::read_to_string(&meta).unwrap().replace(
        &format!("cell: (x: {}, y: {})", only.x(), only.y()),
        &format!("cell: (x: {}, y: 0)", CellId::MAX_COORD),
    );
    std::fs::write(&meta, text).unwrap();
    refused(&dir, "outside the grid");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADB-10 (#751 review S1): a cell folder that is a link out of the source folder is refused
/// and nothing is written through it; a link planted at a file is not written through either.
#[cfg(unix)]
#[test]
fn source_tiles_are_never_written_through_a_link() {
    let forest = forest_document(1);
    let only = forest.sources().cells().next().unwrap();
    let base = scratch("link_out");
    let dir = base.join("terrain");
    let outside = base.join("outside");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join(source_cell_dir(only))).unwrap();
    assert!(matches!(
        write_source_dir(&dir, forest.sources(), &BTreeMap::new()),
        Err(TerrainCookError::SourceFile { .. })
    ));
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing written outside"
    );

    // A link where a tile file goes, to a file outside: refused, and the file keeps its bytes.
    std::fs::remove_file(dir.join(source_cell_dir(only))).unwrap();
    std::fs::create_dir_all(dir.join(source_cell_dir(only))).unwrap();
    let victim = outside.join("victim");
    std::fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&victim, dir.join(source_cell_dir(only)).join(HEIGHT_FILE)).unwrap();
    assert!(write_source_dir(&dir, forest.sources(), &BTreeMap::new()).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    let _ = std::fs::remove_dir_all(&base);
}

/// The files of the one cell of `set` saved under a fresh folder `name`.
fn saved(name: &str, set: &SourceSet) -> PathBuf {
    let dir = scratch(name);
    write_source_dir(&dir, set, &BTreeMap::new()).unwrap();
    dir
}

/// TERR-31: a save renames heights, weights, holes and then the meta. A save that stopped after
/// any of the first three leaves files of two saves under the old meta, and the cell is refused
/// as torn, naming it and exactly the files that changed.
#[test]
fn a_save_that_stopped_part_way_is_refused_as_torn() {
    let grid = GridDesc::default();
    let forest = forest_document(1);
    let only = forest.sources().cells().next().unwrap();
    let mut old = forest.sources().tile(only).unwrap().clone();
    old.layers.push(SourceLayer {
        id: TerrainLayerId(200),
        weights: vec![10; 129 * 129],
    });
    old.holes = vec![false; 128 * 128];
    old.holes[300] = true;
    let mut new = old.clone();
    for h in &mut new.heights {
        *h += 1.5;
    }
    for layer in &mut new.layers {
        for w in &mut layer.weights {
            *w = w.wrapping_add(1);
        }
    }
    new.holes[301] = true;
    let old_set = SourceSet::new(grid, vec![old.clone()]).unwrap();
    let new_set = SourceSet::new(grid, vec![new.clone()]).unwrap();
    let old_dir = saved("torn_old", &old_set);
    let new_dir = saved("torn_new", &new_set);
    let folder = source_cell_dir(only);
    let order = [HEIGHT_FILE, WEIGHTS_FILE, HOLES_FILE];
    for name in order.into_iter().chain([META_FILE]) {
        assert_ne!(
            std::fs::read(old_dir.join(&folder).join(name)).unwrap(),
            std::fs::read(new_dir.join(&folder).join(name)).unwrap(),
            "{name} differs between the saves"
        );
    }

    // The old save with the first `k` renames of the new one done.
    let torn = |name: &str, k: usize| {
        let dir = saved(name, &old_set);
        for file in &order[..k] {
            std::fs::copy(
                new_dir.join(&folder).join(file),
                dir.join(&folder).join(file),
            )
            .unwrap();
        }
        dir
    };
    let refused_as_torn = |dir: &Path, want: &[&str]| match read_source_dir(dir, grid) {
        Err(TerrainCookError::TornSource { cell, path, files }) => {
            assert_eq!(cell, only);
            assert!(path.ends_with(META_FILE), "{path}");
            assert!(path.contains(&folder), "{path}");
            assert_eq!(files, want);
            let text = TerrainCookError::TornSource { cell, path, files }.to_string();
            assert!(
                text.contains(&only.to_string()) && text.contains(want[0]),
                "{text}"
            );
        }
        other => panic!("{want:?}: {other:?}"),
    };
    for k in 1..=3 {
        let dir = torn(&format!("torn_{k}"), k);
        refused_as_torn(&dir, &order[..k]);
        // The document refuses it too, and the cached cook reads cells the same way.
        assert!(matches!(
            TerrainDocument::open(
                &dir,
                grid,
                forest.layers().to_vec(),
                forest.splines().cloned().collect(),
                None
            ),
            Err(TerrainCookError::TornSource { .. })
        ));
        // Finishing the save (the remaining renames, the meta's last) heals it.
        for file in order[k..].iter().chain(&[META_FILE]) {
            std::fs::copy(
                new_dir.join(&folder).join(file),
                dir.join(&folder).join(file),
            )
            .unwrap();
        }
        assert_eq!(
            read_source_dir(&dir, grid).unwrap().0.tile(only),
            Some(&new)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // A save that drops the holes: removed after the new heights and weights, before the meta.
    let mut bare = new.clone();
    bare.holes.clear();
    let bare_dir = saved(
        "torn_bare",
        &SourceSet::new(grid, vec![bare.clone()]).unwrap(),
    );
    assert!(!bare_dir.join(&folder).join(HOLES_FILE).exists());
    let dir = torn("torn_drop", 2);
    std::fs::remove_file(dir.join(&folder).join(HOLES_FILE)).unwrap();
    refused_as_torn(&dir, &order);
    // And the reverse: a holes file the old meta does not name.
    let dir2 = saved("torn_add", &SourceSet::new(grid, vec![bare]).unwrap());
    std::fs::copy(
        old_dir.join(&folder).join(HOLES_FILE),
        dir2.join(&folder).join(HOLES_FILE),
    )
    .unwrap();
    refused_as_torn(&dir2, &[HOLES_FILE]);

    // A clean save opens, and opens to bytes that save again unchanged.
    let (set, _) = read_source_dir(&old_dir, grid).unwrap();
    assert_eq!(set.tile(only), Some(&old));
    assert_eq!(
        write_source_dir(&old_dir, &set, &BTreeMap::new())
            .unwrap()
            .unchanged,
        1
    );
    for dir in [old_dir, new_dir, bare_dir, dir, dir2] {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// TERR-31: the meta's hashes are a function of the tile, and a meta whose hash is wrong,
/// malformed or missing is refused.
#[test]
fn the_meta_holds_each_files_hash() {
    let t = tile(129, 2, true, 31);
    let files = encode_source_tile(&t, &SourceMeta::default()).unwrap();
    assert_eq!(
        files.meta,
        encode_source_tile(&t, &SourceMeta::default()).unwrap().meta
    );
    let hex = |bytes: &[u8]| blake3::hash(bytes).to_hex().to_string();
    for want in [
        format!("    height_blake3: \"{}\",\n", hex(&files.height)),
        format!("    weights_blake3: \"{}\",\n", hex(&files.weights)),
        format!(
            "    holes_blake3: Some(\"{}\"),\n)\n",
            hex(files.holes.as_deref().unwrap())
        ),
    ] {
        assert!(files.meta.contains(&want), "{want}{}", files.meta);
    }
    let bare = tile(129, 1, false, 31);
    assert!(encode_source_tile(&bare, &SourceMeta::default())
        .unwrap()
        .meta
        .contains("    holes_blake3: None,\n"));
    assert!(files.meta.contains("version: 1,"), "still version 1");

    let wrong = |from: &str, to: &str| {
        let mut f = files.clone();
        assert!(f.meta.contains(from));
        f.meta = f.meta.replace(from, to);
        decode_source_tile(&f)
    };
    let weights = hex(&files.weights);
    let flipped = format!(
        "{}{}",
        if weights.starts_with('0') { "1" } else { "0" },
        &weights[1..]
    );
    assert!(matches!(
        wrong(&weights, &flipped),
        Err(TerrainCookError::TornSource { ref files, ref path, .. })
            if files == &[WEIGHTS_FILE] && path == META_FILE
    ));
    for (from, to) in [
        (weights.clone(), weights.to_uppercase()),
        (weights.clone(), weights[..62].to_string()),
        (
            format!("    weights_blake3: \"{weights}\",\n"),
            String::new(),
        ),
    ] {
        match wrong(&from, &to) {
            Err(TerrainCookError::SourceFile { path, .. }) => assert_eq!(path, META_FILE),
            other => panic!("{to}: {other:?}"),
        }
    }
}

/// TERR-28 (#751 review N3): a save under a game's content folder whose source folder's parent
/// links out of it is refused, and nothing appears outside.
#[cfg(unix)]
#[test]
fn a_terrain_save_through_a_linked_parent_is_refused() {
    let forest = forest_document(1);
    let base = scratch("content_link");
    let content = base.join("content");
    let outside = base.join("outside");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, content.join("levels")).unwrap();
    let dir = content.join("levels").join("terrain");
    let refused = |result: Result<_, TerrainCookError>| {
        assert!(
            matches!(result, Err(TerrainCookError::SourceFile { .. })),
            "{result:?}"
        );
    };
    refused(forest.save_in_content(&content, &dir));
    refused(write_source_dir_in_content(
        &content,
        &dir,
        forest.sources(),
        &BTreeMap::new(),
    ));
    // The source folder itself a link out of the content folder: refused too.
    std::os::unix::fs::symlink(&outside, content.join("terrain")).unwrap();
    refused(forest.save_in_content(&content, &content.join("terrain")));
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing written outside"
    );

    // A plain folder under the content folder saves and opens as before.
    let good = content.join("world").join("terrain");
    let report = forest.save_in_content(&content, &good).unwrap();
    assert_eq!(report.written.len(), forest.sources().cells().count());
    let (opened, _) = read_source_dir(&good, GridDesc::default()).unwrap();
    for cell in forest.sources().cells() {
        assert_eq!(opened.tile(cell), forest.sources().tile(cell));
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// TERR-28: a source folder that leads out of the content folder through `..` is refused with
/// nothing written, on every platform.
#[test]
fn a_terrain_save_through_dot_dot_is_refused() {
    let forest = forest_document(1);
    let base = scratch("content_dot_dot");
    let content = base.join("content");
    std::fs::create_dir_all(&content).unwrap();
    for dir in [
        content.join("..").join("escaped"),
        content.join("levels").join("..").join("..").join("escaped"),
        content.join("new").join("..").join("..").join("escaped"),
        base.join("escaped"),
    ] {
        assert!(
            matches!(
                forest.save_in_content(&content, &dir),
                Err(TerrainCookError::SourceFile { .. })
            ),
            "{}",
            dir.display()
        );
    }
    assert!(!base.join("escaped").exists(), "nothing written outside");
    assert!(!content.join("levels").exists() && !content.join("new").exists());
    let _ = std::fs::remove_dir_all(&base);
}
