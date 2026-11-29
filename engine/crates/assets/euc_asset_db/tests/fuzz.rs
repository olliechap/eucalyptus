//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use std::collections::BTreeMap;

use euc_asset_db::{
    builtin_budget_profiles, parse_budget_profiles, AssetDbError, AssetId, BudgetProfile,
    ContentHash, DeclaredRef, EdgeKind, EntryFlags, ImporterMeta, MetaFile, Origin,
    ProvenanceEntry, RegistryWriter, RuntimeRegistry, Severity, SourceFile, SourceList,
};
use euc_memory::CountingAllocator;
use euc_reflect::settings::SettingValue;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const PACKAGE: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;

/// A small cook, as `tests/registry.rs` builds it: a scene and its parts, a texture, a sound, a
/// data file, and two ids that redirect to the texture.
fn fixture() -> RegistryWriter {
    let mut w = RegistryWriter::new();
    w.package(PACKAGE).unwrap();
    let scene = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0001);
    let texture = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0002);
    let rows = [
        (scene, "euc.scene", EntryFlags::default()),
        (
            AssetId::derive(scene, "mesh/Body"),
            "euc.mesh",
            EntryFlags::SUB_ASSET,
        ),
        (texture, "euc.texture", EntryFlags::default()),
        (
            AssetId(0x0193_0000_0000_7000_8000_0000_0000_0003),
            "euc.audio",
            EntryFlags::default(),
        ),
    ];
    for (id, type_name, flags) in rows {
        w.add(id, type_name, flags, 0).unwrap();
    }
    let merged = AssetId(0x0193_0000_0000_7000_8000_0000_0000_0010);
    w.redirect(merged, texture).unwrap();
    w.redirect(AssetId(0x0193_0000_0000_7000_8000_0000_0000_0011), merged)
        .unwrap();
    w
}

fn registries() -> Vec<Vec<u8>> {
    let mut two = RegistryWriter::new();
    two.package(1).unwrap();
    two.package(2).unwrap();
    two.add(AssetId(5), "euc.data", EntryFlags::default(), 1)
        .unwrap();
    vec![
        RegistryWriter::new().finish().unwrap(),
        two.finish().unwrap(),
        fixture().finish().unwrap(),
    ]
}

/// The registry written again from what was read.
fn rewrite(registry: &RuntimeRegistry) -> Vec<u8> {
    let mut w = RegistryWriter::new();
    for &package in registry.packages() {
        w.package(package)
            .expect("a read registry's packages are distinct");
    }
    for entry in registry.entries() {
        let type_name = registry
            .type_name(entry.type_index)
            .expect("a read entry's type is listed");
        w.add(entry.id, type_name, entry.flags, entry.package_hint)
            .expect("a read entry is one the writer takes");
    }
    for (from, to) in registry.redirects() {
        w.redirect(from, to)
            .expect("a read redirect is one the writer takes");
    }
    w.finish().expect("a read registry writes")
}

/// Recomputes the trailer hash, so a mutation reaches the checks behind it.
fn reseal(bytes: &mut [u8]) {
    if bytes.len() >= 32 {
        let body = bytes.len() - 32;
        let hash = *blake3::hash(&bytes[..body]).as_bytes();
        bytes[body..].copy_from_slice(&hash);
    }
}

fn importer(name: &str) -> ImporterMeta {
    ImporterMeta {
        name: name.into(),
        version: 1,
        ..ImporterMeta::default()
    }
}

fn metas() -> Vec<Vec<u8>> {
    let id = AssetId(0x0193_0000_0000_7000_8000_0000_0000_00aa);
    let plain = MetaFile::new(id, "euc.texture", importer("png"));
    let mut rich = MetaFile::new(id, "euc.scene", importer("gltf"));
    rich.importer.settings = BTreeMap::from([
        ("flip".into(), SettingValue::Bool(true)),
        ("lod".into(), SettingValue::Int(-2)),
        ("scale".into(), SettingValue::Float(0.25)),
        ("usage".into(), SettingValue::Text("normal".into())),
    ]);
    rich.tags = vec!["hero".into(), "env".into()];
    rich.description = Some("a \"quoted\" scene\nwith two lines".into());
    rich.budget = Some("prop.small".into());
    rich.references = vec![DeclaredRef {
        id: AssetId(7),
        kind: EdgeKind::Soft,
    }];
    rich.provenance = vec![ProvenanceEntry::new(
        ContentHash::of(b"bytes"),
        Origin::Generated {
            model: "test-model".into(),
            model_version: "1".into(),
            prompt_hash: ContentHash::of(b"a prompt"),
            backend: "claude-code".into(),
            task: Some("T-1".into()),
            run: None,
        },
        "LicenseRef-Studio-Internal",
    )];
    [plain, rich]
        .iter()
        .map(|m| m.to_text().unwrap().into_bytes())
        .collect()
}

fn decode_meta(bytes: &[u8]) -> Result<MetaFile, AssetDbError> {
    let text = std::str::from_utf8(bytes).map_err(|e| AssetDbError::Io(e.to_string()))?;
    MetaFile::parse(text, "fuzz.meta")
}

fn source_lists() -> Vec<Vec<u8>> {
    let file = SourceFile {
        path: "models/crate.glb".into(),
        kind: "model".into(),
        what: "a crate".into(),
        source_url: "https://example.com/crate".into(),
        download_url: String::new(),
        author: "Someone".into(),
        licence: "CC0 1.0 Universal".into(),
        licence_stated: String::new(),
        sha256: "00".repeat(32),
        bytes: 1234,
        changes: String::new(),
        notes: "é".into(),
    };
    let empty = SourceList {
        generated: "2026-10-16".into(),
        set: String::new(),
        files: Vec::new(),
    };
    let one = SourceList {
        set: "kenney".into(),
        files: vec![file],
        ..empty.clone()
    };
    [empty, one]
        .iter()
        .map(|l| serde_json::to_vec(l).unwrap())
        .collect()
}

fn decode_source_list(bytes: &[u8]) -> Result<SourceList, AssetDbError> {
    let text = std::str::from_utf8(bytes).map_err(|e| AssetDbError::Io(e.to_string()))?;
    let list = SourceList::parse(text, "assets.json")?;
    let _ = list.generated_unix_ms();
    Ok(list)
}

fn budget_profiles() -> Vec<Vec<u8>> {
    let custom = vec![BudgetProfile {
        name: "hero".into(),
        asset_types: vec!["euc.scene".into()],
        paths: vec!["meshes/hero/".into()],
        limits: vec![("triangles".into(), 20_000.0)],
        severity: Severity::Warning,
    }];
    [Vec::new(), custom, builtin_budget_profiles()]
        .iter()
        .map(|p| ron::to_string(p).unwrap().into_bytes())
        .collect()
}

fn decode_budget_profiles(bytes: &[u8]) -> Result<Vec<BudgetProfile>, AssetDbError> {
    let text = std::str::from_utf8(bytes).map_err(|e| AssetDbError::Io(e.to_string()))?;
    let profiles = parse_budget_profiles(text, "budget_profiles.ron")?;
    for profile in &profiles {
        profile.selects("euc.scene", Some("meshes/hero/a.glb"));
    }
    Ok(profiles)
}

fn id_texts() -> Vec<Vec<u8>> {
    let id = AssetId(0x0190_f3a2_7c41_7b9e_9d1a_5c2e_8f0b_4d11);
    vec![
        id.to_string().into_bytes(),
        format!("{:032x}", id.0).into_bytes(),
        ContentHash::of(b"x").to_string().into_bytes(),
        ContentHash::of(b"y").to_hex().into_bytes(),
    ]
}

#[test]
fn fuzz_decoders() {
    let registries = registries();
    let metas = metas();
    let source_lists = source_lists();
    let budget_profiles = budget_profiles();
    for seed in &registries {
        RuntimeRegistry::from_bytes(seed.clone()).unwrap();
    }
    for seed in &metas {
        decode_meta(seed).unwrap();
    }
    for seed in &source_lists {
        decode_source_list(seed).unwrap();
    }
    for seed in &budget_profiles {
        decode_budget_profiles(seed).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(
            Target::new("assetdb_registry_mreg", registries, |bytes| {
                round_trip(bytes, |b| RuntimeRegistry::from_bytes(b.to_vec()), rewrite);
                if let Ok(registry) = RuntimeRegistry::from_bytes(bytes.to_vec()) {
                    let ids: Vec<AssetId> = registry
                        .entries()
                        .map(|e| e.id)
                        .chain(registry.redirects().map(|(from, _)| from))
                        .take(16)
                        .collect();
                    for id in ids {
                        registry.resolve(id);
                        registry.type_of(id);
                    }
                    for &package in registry.packages().iter().take(4) {
                        registry.package_index(package);
                    }
                }
            })
            .fixup(|bytes| reseal(bytes)),
        )
        .target(Target::new("assetdb_meta", metas, |bytes| {
            round_trip(bytes, decode_meta, |m| {
                m.to_text().expect("a parsed sidecar writes").into_bytes()
            });
        }))
        .target(Target::new("assetdb_source_list", source_lists, |bytes| {
            round_trip(bytes, decode_source_list, |l| {
                serde_json::to_vec(l).expect("a parsed list writes")
            });
        }))
        .target(Target::new(
            "assetdb_budget_profiles",
            budget_profiles,
            |bytes| {
                round_trip(bytes, decode_budget_profiles, |p| {
                    ron::to_string(p)
                        .expect("parsed profiles write")
                        .into_bytes()
                });
            },
        ))
        // Asset ids and content hashes as `.meta` files, scenes and tools write them.
        .target(Target::new("assetdb_id_text", id_texts(), |bytes| {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return;
            };
            if let Some(id) = AssetId::parse(text) {
                assert_eq!(AssetId::parse(&id.to_string()), Some(id));
            }
            if let Some(hash) = ContentHash::parse(text) {
                assert_eq!(ContentHash::parse(&hash.to_string()), Some(hash));
                hash.prefix_u64();
            }
        }))
        .run_or_panic();
}
