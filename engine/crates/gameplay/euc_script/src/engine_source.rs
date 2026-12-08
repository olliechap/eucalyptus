//! The engine source a plugin's build fingerprint covers (SCRIPT-29, SCRIPT-30).
//!
//! Shared by `euc_script`'s build script, which feeds it to the fingerprint hash, and by this
//! crate's tests. It uses only `std`, so the build script needs no new dependency.
//!
//! The source is the whole engine: every `euc_*` crate the workspace manifest places with a
//! `euc_x = { path = "..." }` entry in `[workspace.dependencies]` (SCRIPT-30), not only those
//! `euc_script` links, since a plugin also links engine crates `euc_script` does not (such as
//! `euc_gameplay` or `euc_physics`) and rustc's `TypeId` does not follow their source. From
//! those crates and the root the walk also follows each `euc_*` key in a `[dependencies]`,
//! `[build-dependencies]` or target-specific dependency table (not `[dev-dependencies]`), so a
//! linked engine crate the workspace gives no path for is named in `missing`. For each crate the walk covers its `Cargo.toml`, its `build.rs` and every
//! file under `src/` but hidden files and editor leftovers ([`is_source`]: `.DS_Store`, `.swp`,
//! `~`, `.orig`, `.rej`, `.bak`), by its path relative to the workspace and its bytes with
//! `\r\n` read as `\n`, so two checkouts of one commit give the same bytes whatever their line
//! endings or their editors. A data file under `src/` that a crate includes (`include_str!`) is
//! covered as long as its name is not hidden or a leftover; files outside `src/` that a crate
//! includes are not covered.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The engine source `root` links, in a fixed order: each crate's manifest, build script and
/// `src/` files as `(path relative to the workspace, file)`, sorted by crate name then path.
/// `missing` names each `euc_*` dependency the workspace manifest gives no path for.
#[derive(Debug, Default)]
pub struct EngineSource {
    /// `(relative path, absolute path)` for every file the fingerprint reads.
    pub files: Vec<(String, PathBuf)>,
    /// The crates' folders, for `cargo:rerun-if-changed`.
    pub dirs: Vec<PathBuf>,
    /// `euc_*` dependencies with no `path` in the workspace manifest.
    pub missing: Vec<String>,
}

/// Walks every engine crate the workspace manifest at `workspace_manifest` places, and
/// `root_crate` (a crate folder) with the `euc_*` crates it and they link, resolving names
/// through that manifest. A placed crate with no `Cargo.toml` is named in `missing`.
pub fn engine_source(
    workspace_manifest: &Path,
    root_crate: &Path,
) -> std::io::Result<EngineSource> {
    // Canonical, so a manifest reached through `../..` still has the workspace as a prefix.
    let workspace_manifest = std::fs::canonicalize(workspace_manifest)?;
    let root_crate = std::fs::canonicalize(root_crate)?;
    let root_crate = root_crate.as_path();
    let workspace = workspace_manifest
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let paths = workspace_paths(&std::fs::read_to_string(&workspace_manifest)?);
    let mut crates: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut missing = BTreeSet::new();
    let root_name = root_crate
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut queue: Vec<(String, PathBuf)> = paths
        .iter()
        .map(|(name, rel)| (name.clone(), workspace.join(rel)))
        .collect();
    // Popped first, so the root is read from the folder it was given.
    queue.push((root_name, root_crate.to_path_buf()));
    while let Some((name, dir)) = queue.pop() {
        if crates.contains_key(&name) {
            continue;
        }
        if !dir.join("Cargo.toml").is_file() {
            missing.insert(name);
            continue;
        }
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml"))?;
        crates.insert(name, dir);
        for dep in linked_engine_deps(&manifest) {
            if crates.contains_key(&dep) {
                continue;
            }
            match paths.get(&dep) {
                Some(rel) => queue.push((dep, workspace.join(rel))),
                None => {
                    missing.insert(dep);
                }
            }
        }
    }
    let mut source = EngineSource {
        missing: missing.into_iter().collect(),
        ..EngineSource::default()
    };
    for dir in crates.values() {
        let mut files = Vec::new();
        for name in ["Cargo.toml", "build.rs"] {
            let file = dir.join(name);
            if file.is_file() {
                files.push(file);
            }
        }
        collect(&dir.join("src"), &mut files)?;
        let mut named: Vec<(String, PathBuf)> = files
            .into_iter()
            .map(|file| (relative(&workspace, &file), file))
            .collect();
        named.sort();
        source.files.extend(named);
        source.dirs.push(dir.clone());
    }
    Ok(source)
}

/// Feeds the source to `feed` in order: for each file its relative path, its length and its
/// bytes (`\r\n` as `\n`), each part framed so no two sources give the same stream.
pub fn feed(source: &EngineSource, mut feed: impl FnMut(&[u8])) -> std::io::Result<()> {
    feed(b"engine-source/1\n");
    for (rel, file) in &source.files {
        let bytes = normalise(std::fs::read(file)?);
        feed(&(rel.len() as u64).to_le_bytes());
        feed(rel.as_bytes());
        feed(&(bytes.len() as u64).to_le_bytes());
        feed(&bytes);
    }
    for name in &source.missing {
        feed(b"missing ");
        feed(name.as_bytes());
        feed(b"\n");
    }
    Ok(())
}

/// `euc_x = { path = "..." }` lines of the workspace manifest's `[workspace.dependencies]`.
fn workspace_paths(manifest: &str) -> BTreeMap<String, String> {
    let mut paths = BTreeMap::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_deps = line == "[workspace.dependencies]";
            continue;
        }
        if !in_deps || !line.starts_with("euc_") {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let Some(after) = value.split("path").nth(1) else {
            continue;
        };
        let mut quoted = after.split('"');
        if let (Some(_), Some(path)) = (quoted.next(), quoted.next()) {
            paths.insert(name.to_string(), path.to_string());
        }
    }
    paths
}

/// The `euc_*` crates a manifest links: keys of its dependency tables other than
/// `[dev-dependencies]`, in `name = ...`, `name.workspace = true` or `[dependencies.name]` form.
fn linked_engine_deps(manifest: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut in_deps = false;
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            let header = header.trim_end_matches(']').trim();
            let linked = |table: &str| {
                (table.ends_with("dependencies") || table.ends_with("dependencies\""))
                    && !table.ends_with("dev-dependencies")
            };
            in_deps = linked(header);
            // `[dependencies.euc_x]` and `[target.'cfg(..)'.dependencies.euc_x]`.
            if let Some((table, name)) = header.rsplit_once('.')
                && linked(table)
                && name.starts_with("euc_")
            {
                deps.insert(name.to_string());
            }
            continue;
        }
        if !in_deps || !line.starts_with("euc_") {
            continue;
        }
        let key = line
            .split(['=', '.', ' '])
            .next()
            .unwrap_or_default()
            .trim();
        if !key.is_empty() {
            deps.insert(key.to_string());
        }
    }
    deps
}

/// Every source file under `dir`, recursively; nothing if `dir` is absent.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries {
        let path = entry?.path();
        if !is_source(&path) {
            continue;
        }
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// Whether `path` is part of the source: not hidden (`.DS_Store`, `.foo.swp`, `.git`) and not
/// an editor or patch leftover (`~`, `.orig`, `.rej`, `.bak`, `.swp`), which a checkout of the
/// same commit on another machine would not have (SCRIPT-29 review S2).
pub fn is_source(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    !name.starts_with('.')
        && !name.ends_with('~')
        && ![".orig", ".rej", ".bak", ".swp"]
            .iter()
            .any(|ext| name.ends_with(ext))
}

/// `file` relative to `workspace`, with `/` separators.
fn relative(workspace: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(workspace).unwrap_or(file);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .filter(|c| c != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// `\r\n` read as `\n`.
fn normalise(bytes: Vec<u8>) -> Vec<u8> {
    if !bytes.contains(&b'\r') {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes `feed` gives for `root` in `workspace`.
    fn stream(workspace: &Path, root: &str) -> Vec<u8> {
        let source = engine_source(&workspace.join("Cargo.toml"), &workspace.join(root)).unwrap();
        let mut out = Vec::new();
        feed(&source, |bytes| out.extend_from_slice(bytes)).unwrap();
        out
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A workspace where `euc_a` links `euc_b` (and `euc_d` on one target, by table) and only
    /// tests with `euc_c`, which the workspace places too.
    fn workspace(name: &str) -> euc_verify_harness::ScratchDir {
        let dir = euc_verify_harness::scratch_dir(name);
        write(
            &dir.join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\n\
             euc_a = { path = \"crates/euc_a\" }\n\
             euc_b = { path = \"crates/core/euc_b\" }\n\
             euc_c = { path = \"crates/euc_c\" }\n\
             euc_d = { path = \"crates/euc_d\" }\n\
             serde = \"1\"\n",
        );
        write(
            &dir.join("crates/euc_a/Cargo.toml"),
            "[package]\nname = \"euc_a\"\n\n[dependencies]\neuc_b.workspace = true\nserde = { workspace = true }\n\n\
             [target.'cfg(unix)'.dependencies.euc_d]\nworkspace = true\n\n\
             [dev-dependencies]\neuc_c = { workspace = true }\n",
        );
        write(&dir.join("crates/euc_a/src/lib.rs"), "pub use euc_b::B;\n");
        write(&dir.join("crates/euc_a/tests/t.rs"), "#[test] fn t() {}\n");
        write(
            &dir.join("crates/core/euc_b/Cargo.toml"),
            "[package]\nname = \"euc_b\"\n",
        );
        write(
            &dir.join("crates/core/euc_b/src/lib.rs"),
            "pub struct B { pub x: u32 }\n",
        );
        write(
            &dir.join("crates/core/euc_b/src/inner/mod.rs"),
            "// inner\n",
        );
        write(
            &dir.join("crates/euc_c/Cargo.toml"),
            "[package]\nname = \"euc_c\"\n",
        );
        write(&dir.join("crates/euc_c/src/lib.rs"), "pub struct C;\n");
        write(
            &dir.join("crates/euc_d/Cargo.toml"),
            "[package]\nname = \"euc_d\"\n",
        );
        write(&dir.join("crates/euc_d/src/lib.rs"), "pub struct D;\n");
        dir
    }

    /// SCRIPT-30: every crate the workspace places is covered, linked by the root or not
    /// (`euc_c` is only `euc_a`'s dev-dependency); tests are not.
    #[test]
    fn the_walk_covers_every_engine_crate_the_workspace_places() {
        let dir = workspace("euc_engine_source_walk");
        let source = engine_source(&dir.join("Cargo.toml"), &dir.join("crates/euc_a")).unwrap();
        let rels: Vec<&str> = source.files.iter().map(|(rel, _)| rel.as_str()).collect();
        assert_eq!(
            rels,
            [
                "crates/euc_a/Cargo.toml",
                "crates/euc_a/src/lib.rs",
                "crates/core/euc_b/Cargo.toml",
                "crates/core/euc_b/src/inner/mod.rs",
                "crates/core/euc_b/src/lib.rs",
                "crates/euc_c/Cargo.toml",
                "crates/euc_c/src/lib.rs",
                "crates/euc_d/Cargo.toml",
                "crates/euc_d/src/lib.rs",
            ]
        );
        assert!(source.missing.is_empty(), "{:?}", source.missing);
    }

    #[test]
    fn a_changed_engine_source_changes_the_fingerprint_input_and_nothing_else_does() {
        let dir = workspace("euc_engine_source_change");
        let base = stream(&dir, "crates/euc_a");
        assert_eq!(
            stream(&dir, "crates/euc_a"),
            base,
            "the same source, the same input"
        );

        // A test file, a line ending and editor or Finder leftovers do not change it.
        for leftover in [
            ".DS_Store",
            "lib.rs~",
            ".lib.rs.swp",
            "lib.rs.orig",
            "x.bak",
        ] {
            write(&dir.join("crates/core/euc_b/src").join(leftover), "junk");
        }
        write(&dir.join("crates/euc_a/tests/t.rs"), "#[test] fn u() {}\n");
        write(
            &dir.join("crates/core/euc_b/src/lib.rs"),
            "pub struct B { pub x: u32 }\r\n",
        );
        assert_eq!(stream(&dir, "crates/euc_a"), base);

        // A layout change in a linked crate does, as does a renamed or added file.
        write(
            &dir.join("crates/core/euc_b/src/lib.rs"),
            "pub struct B { pub x: u64 }\n",
        );
        let changed = stream(&dir, "crates/euc_a");
        assert_ne!(changed, base, "a linked crate's source changed");
        write(
            &dir.join("crates/core/euc_b/src/lib.rs"),
            "pub struct B { pub x: u32 }\n",
        );
        assert_eq!(stream(&dir, "crates/euc_a"), base);
        write(&dir.join("crates/core/euc_b/src/extra.rs"), "\n");
        assert_ne!(stream(&dir, "crates/euc_a"), base, "a file was added");
        std::fs::remove_file(dir.join("crates/core/euc_b/src/extra.rs")).unwrap();
        assert_eq!(stream(&dir, "crates/euc_a"), base);

        // SCRIPT-30: so does a crate the root does not link, which a plugin may.
        write(&dir.join("crates/euc_c/src/lib.rs"), "pub struct C(u8);\n");
        assert_ne!(
            stream(&dir, "crates/euc_a"),
            base,
            "an engine crate outside the root's closure changed"
        );
    }

    #[test]
    fn a_placed_crate_with_no_manifest_is_named() {
        let dir = workspace("euc_engine_source_unplaced");
        std::fs::remove_file(dir.join("crates/euc_c/Cargo.toml")).unwrap();
        let source = engine_source(&dir.join("Cargo.toml"), &dir.join("crates/euc_a")).unwrap();
        assert_eq!(source.missing, ["euc_c"]);
    }

    #[test]
    fn a_dependency_the_workspace_cannot_place_is_named() {
        let dir = workspace("euc_engine_source_missing");
        write(
            &dir.join("crates/core/euc_b/Cargo.toml"),
            "[package]\nname = \"euc_b\"\n\n[dependencies]\neuc_zz = { git = \"x\" }\n",
        );
        let source = engine_source(&dir.join("Cargo.toml"), &dir.join("crates/euc_a")).unwrap();
        assert_eq!(source.missing, ["euc_zz"]);
    }

    /// Review L3: the digest the build script folded into `BUILD_FINGERPRINT` is this walk's,
    /// over the tree this crate was built from.
    #[test]
    fn the_built_fingerprint_holds_this_walk_s_digest() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = engine_source(&crate_dir.join("../../../Cargo.toml"), crate_dir).unwrap();
        let mut hash = blake3::Hasher::new();
        feed(&source, |bytes| {
            hash.update(bytes);
        })
        .unwrap();
        assert_eq!(
            *hash.finalize().as_bytes(),
            crate::plugin::ENGINE_SOURCE_DIGEST,
            "the build script hashed another walk than this one"
        );
    }

    /// SCRIPT-30: the real tree's walk covers every engine crate, those a plugin links beside
    /// this one included.
    #[test]
    fn this_crate_s_fingerprint_covers_the_whole_engine() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = engine_source(&crate_dir.join("../../../Cargo.toml"), crate_dir).unwrap();
        assert!(source.missing.is_empty(), "{:?}", source.missing);
        let crates: BTreeSet<String> = source
            .dirs
            .iter()
            .map(|d| d.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for covered in [
            "euc_script",
            "euc_ecs",
            "euc_kernel",
            "euc_memory",
            "euc_platform",
            // Not linked by this crate, but by plugins.
            "euc_gameplay",
            "euc_physics",
            "euc_verify_harness",
        ] {
            assert!(
                crates.contains(covered),
                "{covered} missing from {crates:?}"
            );
        }
        let manifest = std::fs::read_to_string(crate_dir.join("../../../Cargo.toml")).unwrap();
        assert_eq!(
            crates.len(),
            workspace_paths(&manifest).len(),
            "every crate the workspace places"
        );
        assert!(source
            .files
            .iter()
            .any(|(rel, _)| rel == "crates/core/euc_ecs/src/lib.rs"));
    }
}
