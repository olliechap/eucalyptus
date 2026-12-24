//! The seeded corpus generator (module spec, What to build item 21): a dependency graph and a
//! runtime registry of any size, the same from one seed on every machine, for the scale tests
//! and the 5M-asset benches (ADB-07). [`write_files`] writes it out as sources and `.meta` files
//! (ADB-12).
//!
//! The mix, of `sources` assets:
//! - textures 50%, with no edges;
//! - materials 20%: 2 to 4 hard edges to textures, and every 100th also one to `hot_texture`
//!   (10,000 at 5M);
//! - meshes 18%: 1 to 3 hard edges to materials, and 0 or 1 build edge to a texture;
//! - scenes 10%: 4 to 16 hard edges to meshes, and 0 to 2 soft edges to scenes;
//! - cells 2%: 1 to 4 hard edges to scenes; `bench_cell` instead takes scenes until its hard
//!   closure reaches 20,000 assets.
//!
//! Planted on top: 64 cycles of build edges among meshes, 2 to 6 long, which are the only cook
//! cycles, and 16 cycles of soft edges among scenes, which are none.

#![allow(dead_code)] // Each test binary uses part of it.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

use euc_asset_db::{
    meta_path_for, types, AssetId, DeclaredRef, DependencyGraph, EdgeKind, EdgeMask, EntryFlags,
    ImporterMeta, MetaFile, RegistryWriter,
};

/// The one package the corpus registry lists.
pub const PACKAGE: u128 = 0x0adb_0700_0000_0000_0000_0000_0000_0001;
/// The hard closure `bench_cell` grows to.
pub const CELL_CLOSURE: usize = 20_000;
/// Planted cook cycles.
pub const PLANTED: usize = 64;
/// Planted soft-only cycles.
pub const SOFT_PLANTED: usize = 16;

/// A generated corpus.
pub struct Corpus {
    pub graph: DependencyGraph,
    /// The `.mreg` of every asset, in one package.
    pub registry_bytes: Vec<u8>,
    /// The texture every 100th material references.
    pub hot_texture: AssetId,
    /// The cell whose hard closure is about [`CELL_CLOSURE`] assets.
    pub bench_cell: AssetId,
    /// The planted cook cycles, each sorted, the list sorted.
    pub planted: Vec<Vec<AssetId>>,
    /// The planted soft cycles, each sorted, the list sorted.
    pub soft_planted: Vec<Vec<AssetId>>,
    pub textures: Vec<AssetId>,
    pub materials: Vec<AssetId>,
    pub meshes: Vec<AssetId>,
    pub scenes: Vec<AssetId>,
    pub cells: Vec<AssetId>,
}

impl Corpus {
    /// Every asset, by kind.
    pub fn all(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.textures
            .iter()
            .chain(&self.materials)
            .chain(&self.meshes)
            .chain(&self.scenes)
            .chain(&self.cells)
            .copied()
    }

    pub fn len(&self) -> usize {
        self.textures.len()
            + self.materials.len()
            + self.meshes.len()
            + self.scenes.len()
            + self.cells.len()
    }
}

/// A small xorshift, seeded, never zero.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self((seed ^ 0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn pick(&mut self, from: &[AssetId]) -> AssetId {
        from[self.below(from.len())]
    }
}

/// The id of the corpus's `index`th asset: 128 bits of blake3 keyed by the seed.
pub fn corpus_id(seed: u64, index: u64) -> AssetId {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&seed.to_le_bytes());
    key[8..16].copy_from_slice(b"adb07id\0");
    let hash = blake3::keyed_hash(&key, &index.to_le_bytes());
    AssetId(u128::from_le_bytes(
        hash.as_bytes()[..16].try_into().expect("16 bytes"),
    ))
}

/// Builds the corpus of `sources` assets from `seed`. Needs at least 5,000 assets, so the
/// planted cycles find room.
pub fn corpus(sources: usize, seed: u64) -> Corpus {
    assert!(
        sources >= 5_000,
        "the corpus needs room for its planted cycles"
    );
    let ids: Vec<AssetId> = (0..sources as u64).map(|i| corpus_id(seed, i)).collect();
    {
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|w| w[0] != w[1]), "an id repeats");
        assert!(sorted[0] != AssetId::NONE, "the none id");
    }
    let counts = [
        sources * 50 / 100,
        sources * 20 / 100,
        sources * 18 / 100,
        sources * 10 / 100,
    ];
    let mut rest = ids.as_slice();
    let mut take = |n: usize| {
        let (head, tail) = rest.split_at(n);
        rest = tail;
        head.to_vec()
    };
    let textures = take(counts[0]);
    let materials = take(counts[1]);
    let meshes = take(counts[2]);
    let scenes = take(counts[3]);
    let cells = rest.to_vec();
    let hot_texture = textures[0];
    let plain_textures = &textures[1..];
    let mut rng = Rng::new(seed);
    let mut graph = DependencyGraph::new();

    // Materials, then meshes, scenes and cells: each kind points only at kinds made before
    // it, so the cycle upkeep has little to walk while the graph is built.
    for (i, material) in materials.iter().enumerate() {
        let mut edges: Vec<(AssetId, EdgeKind)> = (0..2 + rng.below(3))
            .map(|_| (rng.pick(plain_textures), EdgeKind::Hard))
            .collect();
        if i % 100 == 0 {
            edges.push((hot_texture, EdgeKind::Hard));
        }
        graph.set_edges(*material, &edges);
    }

    // The planted cook cycles: distinct meshes, each with a build edge to the next.
    let mut used = BTreeSet::new();
    let mut next_in_cycle: Vec<Option<AssetId>> = vec![None; meshes.len()];
    let mut planted = Vec::with_capacity(PLANTED);
    for c in 0..PLANTED {
        let len = 2 + c % 5;
        let mut members = Vec::with_capacity(len);
        while members.len() < len {
            let at = rng.below(meshes.len());
            if used.insert(at) {
                members.push(at);
            }
        }
        for (k, at) in members.iter().enumerate() {
            next_in_cycle[*at] = Some(meshes[members[(k + 1) % len]]);
        }
        let mut cycle: Vec<AssetId> = members.iter().map(|at| meshes[*at]).collect();
        cycle.sort();
        planted.push(cycle);
    }
    planted.sort();
    for (i, mesh) in meshes.iter().enumerate() {
        let mut edges: Vec<(AssetId, EdgeKind)> = (0..1 + rng.below(3))
            .map(|_| (rng.pick(&materials), EdgeKind::Hard))
            .collect();
        if rng.below(2) == 1 {
            edges.push((rng.pick(plain_textures), EdgeKind::Build));
        }
        if let Some(next) = next_in_cycle[i] {
            edges.push((next, EdgeKind::Build));
        }
        graph.set_edges(*mesh, &edges);
    }

    // The planted soft cycles among scenes.
    let mut used = BTreeSet::new();
    let mut soft_next: Vec<Option<AssetId>> = vec![None; scenes.len()];
    let mut soft_planted = Vec::with_capacity(SOFT_PLANTED);
    for c in 0..SOFT_PLANTED {
        let len = 2 + c % 4;
        let mut members = Vec::with_capacity(len);
        while members.len() < len {
            let at = rng.below(scenes.len());
            if used.insert(at) {
                members.push(at);
            }
        }
        for (k, at) in members.iter().enumerate() {
            soft_next[*at] = Some(scenes[members[(k + 1) % len]]);
        }
        let mut cycle: Vec<AssetId> = members.iter().map(|at| scenes[*at]).collect();
        cycle.sort();
        soft_planted.push(cycle);
    }
    soft_planted.sort();
    for (i, scene) in scenes.iter().enumerate() {
        let mut edges: Vec<(AssetId, EdgeKind)> = (0..4 + rng.below(13))
            .map(|_| (rng.pick(&meshes), EdgeKind::Hard))
            .collect();
        for _ in 0..rng.below(3) {
            edges.push((rng.pick(&scenes), EdgeKind::Soft));
        }
        if let Some(next) = soft_next[i] {
            edges.push((next, EdgeKind::Soft));
        }
        graph.set_edges(*scene, &edges);
    }

    for cell in &cells[1..] {
        let edges: Vec<(AssetId, EdgeKind)> = (0..1 + rng.below(4))
            .map(|_| (rng.pick(&scenes), EdgeKind::Hard))
            .collect();
        graph.set_edges(*cell, &edges);
    }
    // The bench cell: scenes from a random start until its hard closure (itself included)
    // reaches CELL_CLOSURE assets, or the scenes run out.
    let bench_cell = cells[0];
    let start = rng.below(scenes.len());
    let mut seen: BTreeSet<AssetId> = BTreeSet::from([bench_cell]);
    let mut cell_edges = Vec::new();
    for k in 0..scenes.len() {
        if seen.len() >= CELL_CLOSURE {
            break;
        }
        let scene = scenes[(start + k) % scenes.len()];
        cell_edges.push((scene, EdgeKind::Hard));
        let mut queue = vec![scene];
        seen.insert(scene);
        while let Some(id) = queue.pop() {
            for dep in graph.dependencies(id, EdgeMask::HARD) {
                if seen.insert(dep) {
                    queue.push(dep);
                }
            }
        }
    }
    graph.set_edges(bench_cell, &cell_edges);

    let mut writer = RegistryWriter::new();
    writer.package(PACKAGE).expect("one package");
    let kinds: [(&[AssetId], &str, EntryFlags); 5] = [
        (&textures, "euc.texture", EntryFlags::default()),
        (&materials, "euc.material", EntryFlags::default()),
        (&meshes, "euc.mesh", EntryFlags::SUB_ASSET),
        (&scenes, "euc.scene", EntryFlags::default()),
        (&cells, "euc.cell", EntryFlags::default()),
    ];
    for (ids, type_name, flags) in kinds {
        for id in ids {
            writer.add(*id, type_name, flags, 0).expect("a fresh id");
        }
    }
    let registry_bytes = writer.finish().expect("a registry");

    Corpus {
        graph,
        registry_bytes,
        hot_texture,
        bench_cell,
        planted,
        soft_planted,
        textures,
        materials,
        meshes,
        scenes,
        cells,
    }
}

/// Writes `bytes` at `path`, last changed `secs` seconds after the epoch, so a cache written
/// later trusts its stamp.
pub fn write_aged(path: &Path, bytes: &[u8], secs: u64) {
    use std::io::Write;
    let mut file = std::fs::File::create(path).expect("creates a file");
    file.write_all(bytes).expect("writes a file");
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
        .expect("sets the time");
}

/// Writes the corpus under `root` as one small source and its sidecar per asset, 1,000 assets
/// to a folder, each edge a declared reference. Returns the source paths, in the order of
/// [`Corpus::all`].
pub fn write_files(one: &Corpus, root: &Path) -> Vec<String> {
    let kinds = [
        (&one.textures, "textures", "png", types::TEXTURE),
        (&one.materials, "materials", "ron", types::MATERIAL),
        (&one.meshes, "meshes", "glb", types::SCENE),
        (&one.scenes, "scenes", "ron", types::DATA),
        (&one.cells, "cells", "ron", types::DATA),
    ];
    let mut paths = Vec::with_capacity(one.len());
    for (ids, folder, extension, type_id) in kinds {
        for (i, id) in ids.iter().enumerate() {
            let dir = format!("{folder}/{:03}", i / 1_000);
            if i % 1_000 == 0 {
                std::fs::create_dir_all(root.join(&dir)).expect("makes a folder");
            }
            let rel = format!("{dir}/{folder}_{i:06}.{extension}");
            let source = root.join(&rel);
            write_aged(&source, format!("source {id}").as_bytes(), 1_000);
            let mut meta = MetaFile::new(
                *id,
                type_id,
                ImporterMeta {
                    name: extension.into(),
                    version: 1,
                    ..ImporterMeta::default()
                },
            );
            meta.tags = vec![folder.to_string()];
            meta.references = one
                .graph
                .edges(*id)
                .into_iter()
                .map(|(id, kind)| DeclaredRef { id, kind })
                .collect();
            let text = meta.to_text().expect("a sidecar");
            write_aged(&meta_path_for(&source), text.as_bytes(), 1_000);
            paths.push(rel);
        }
    }
    paths
}
