//! The crates a change reaches, for `ci --affected` (build-system spec, item 7; BUILD-51). Each
//! changed path from git counts as a change to:
//!
//! - the workspace member whose folder holds it;
//! - every member whose Rust source names it, or a folder it is in, in a string: tests that read
//!   the docs, another crate's files or the pipeline ([`Reads`]);
//! - for `engine/Cargo.toml`, the members that take a changed `[workspace.dependencies]` entry,
//!   directly or through another package; for `engine/Cargo.lock`, the members with a changed
//!   package among their third-party ones ([`lock_members`]).
//!
//! Then [`euc_build::affected_crates`] follows the dependencies. The toolchain, Cargo's config,
//! any other part of the workspace manifest and the check's own files reach everything.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use euc_build::{affected_crates, owners_of, Member};
use toml_edit::{DocumentMut, Item};

use crate::layers::{package_name, read, workspace_members};
use crate::manifest::{dependencies, DepKind};

pub const USAGE: &str = "cargo run -p xtask -- affected [--base <ref>]";

/// Members whose tests build or start another member, which no manifest says.
const STARTS: [(&str, &str); 3] = [
    ("euc_engine_mcp", "script_fixture_plugin"),
    ("euc_script", "script_fixture_plugin"),
    ("euc_verify_bots", "euc_engine_mcp"),
];

/// Files a member's tests read that its own sources do not name in a string: the folder they are
/// in, and what the files' names end with. Found by watching what every test program opened.
const READS: [(&str, &str, &str); 3] = [
    // The plugin fingerprint covers the engine's source (SCRIPT-29).
    ("euc_script", "engine/", ""),
    ("euc_script_engine_api", "docs/", ".settings.ron"),
    ("euc_verify_scenes", "engine/crates/ai-tooling/", ".rs"),
];

/// The files that decide what a run checks. A change to one gets the full check: a mistake in it
/// could leave out the test that would find the mistake (reviews/build51-ruling.md).
const THE_CHECK: [&str; 8] = [
    "engine/ci/",
    "engine/crates/build-ops/euc_build/src/ci.rs",
    "engine/crates/build-ops/euc_build/src/resume.rs",
    "engine/xtask/src/affected.rs",
    "engine/xtask/src/layers.rs",
    "engine/xtask/src/main.rs",
    "engine/xtask/src/manifest.rs",
    "engine/xtask/src/test_jobs.rs",
];

/// The members, with what each manifest's dependency tables name (target-specific ones too).
pub fn members(workspace: &Path) -> Result<Vec<Member>, String> {
    let manifest = read(&workspace.join("Cargo.toml"))?;
    let mut found = Vec::new();
    for dir in workspace_members(&manifest) {
        let text = read(&workspace.join(&dir).join("Cargo.toml"))?;
        if let Some(name) = package_name(&text) {
            found.push((name, format!("engine/{dir}"), text));
        }
    }
    let names: BTreeSet<String> = found.iter().map(|(n, _, _)| n.clone()).collect();
    Ok(found
        .into_iter()
        .map(|(name, dir, text)| {
            let (mut deps, mut dev_deps) = (Vec::new(), Vec::new());
            for dep in dependencies(&text) {
                if !names.contains(&dep.package) || dep.package == name {
                    continue;
                }
                match dep.kind {
                    DepKind::Dev => dev_deps.push(dep.package),
                    DepKind::Normal | DepKind::Build => deps.push(dep.package),
                }
            }
            for (member, starts) in STARTS {
                if member == name && names.contains(starts) {
                    dev_deps.push(starts.to_string());
                }
            }
            Member {
                name,
                dir,
                deps,
                dev_deps,
            }
        })
        .collect())
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Paths changed since the commit `merge_base`, committed or not, and files git does not track
/// yet; relative to the repository root. A renamed file counts under both names.
fn changed_paths(repo: &Path, merge_base: &str) -> Result<Vec<String>, String> {
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for listing in [
        git(repo, &["diff", "--name-only", "--no-renames", merge_base])?,
        git(repo, &["ls-files", "--others", "--exclude-standard"])?,
    ] {
        paths.extend(
            listing
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string),
        );
    }
    Ok(paths.into_iter().collect())
}

/// The paths a crate's Rust sources name in strings, for the files it reads outside its folder.
pub struct Reads {
    /// Named with `../` in front: relative to a folder above the source file.
    up: BTreeSet<String>,
    /// Named without, as in `root.join("docs/guide")`, in a crate that walks up somewhere.
    plain: BTreeSet<String>,
    /// A source file climbs to a folder above the crate and lists folders, so it may read every
    /// crate's sources and manifests, as the tests that hold every crate to a rule do.
    scans: bool,
}

impl Reads {
    /// Reads one crate's sources. Comments are left out.
    pub fn of(sources: impl IntoIterator<Item = String>) -> Reads {
        let (mut up, mut plain) = (BTreeSet::new(), BTreeSet::new());
        let (mut walks_up, mut scans) = (false, false);
        for source in sources {
            let mut climbs_to_a_folder = false;
            for line in source.lines() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                walks_up |= line.contains(".ancestors()") || line.contains("project_root(");
                for (before, text) in strings(line) {
                    // A format string's path is known up to its first hole.
                    let text = match text.split_once('{') {
                        Some((known, _)) => known.rsplit_once('/').map_or("", |(dir, _)| dir),
                        None => text,
                    };
                    let mut rest = text.trim_start_matches('/');
                    let mut climbed = false;
                    while let Some(after) = rest.strip_prefix("../") {
                        (rest, climbed) = (after, true);
                    }
                    walks_up |= climbed || rest == "..";
                    let rest = rest.trim_end_matches('/');
                    // `..` alone stays in the crate when the file is in a folder of it.
                    climbs_to_a_folder |= climbed && matches!(rest, "" | "..");
                    if rest.is_empty() || rest == ".." || rest.contains(char::is_whitespace) {
                        continue;
                    }
                    // One plain word is a path only where the code makes one of it.
                    let word = !climbed && !rest.contains(['/', '.']);
                    if word && !PATH_CALLS.iter().any(|call| before.ends_with(call)) {
                        continue;
                    }
                    if climbed { &mut up } else { &mut plain }.insert(rest.to_string());
                }
            }
            scans |= climbs_to_a_folder && source.contains("read_dir(");
        }
        if !walks_up {
            plain.clear();
        }
        Reads { up, plain, scans }
    }

    /// Whether the crate names `path`, or a folder it is in. A string may be relative to the
    /// repository, `engine/`, `engine/crates/` or a crate group; with neither `../` nor a `/` in
    /// it, only to the first two, or every crate with a "world" in a string would read them all.
    pub fn names(&self, path: &str) -> bool {
        if self.scans && path.starts_with("engine/") && !path.ends_with(".md") {
            return true;
        }
        let engine = path.strip_prefix("engine/");
        let crates = engine.and_then(|p| p.strip_prefix("crates/"));
        let group = crates.and_then(|p| p.split_once('/')).map(|(_, p)| p);
        let named = |at: Option<&str>, in_crates: bool| {
            at.into_iter()
                .flat_map(|p| {
                    let ends = p.match_indices('/').map(|(i, _)| i).chain([p.len()]);
                    ends.map(|end| &p[..end])
                })
                .any(|part| {
                    self.up.contains(part)
                        || ((!in_crates || part.contains('/')) && self.plain.contains(part))
                })
        };
        named(Some(path), false)
            || named(engine, false)
            || named(crates, true)
            || named(group, true)
    }
}

/// The files built into a crate, which change it for every crate built on it: what its
/// `include_str!` and `include_bytes!` name, and all its build script names. What the rest of
/// its sources name is read when its own tests run.
fn built_in(dir: &Path, texts: &[String]) -> Result<Reads, String> {
    let mut lines = Vec::new();
    for text in texts {
        // The path may stand on the line after the macro's name.
        for name in ["include_str!(", "include_bytes!("] {
            for (at, _) in text.match_indices(name) {
                let after = text[at + name.len()..].trim_start();
                if let Some(path) = after.strip_prefix('"').and_then(|t| t.split('"').next()) {
                    lines.push(format!("\"{path}\""));
                }
            }
        }
    }
    let script = dir.join("build.rs");
    if script.is_file() {
        lines.push(read(&script)?);
    }
    Ok(Reads::of(lines))
}

/// What stands before a string that code takes as a path.
const PATH_CALLS: [&str; 4] = ["join(", "push(", "Path::new(", "PathBuf::from("];

/// The string literals on `line`, each with the code between it and the one before.
fn strings(line: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut parts = line.split('"');
    std::iter::from_fn(move || Some((parts.next()?, parts.next()?)))
}

/// Every `.rs` file's text under `dir`.
fn sources(dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            sources(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(read(&path)?);
        }
    }
    Ok(())
}

/// One package of a lock file: what it is, and the packages it depends on by the lock's names.
struct Locked {
    identity: String,
    deps: Vec<String>,
    third_party: bool,
}

/// Each member's third-party packages in a lock file, directly or through others, by name with
/// version, source and checksum. A member's own members are not followed: what they pull in
/// changes them, and [`affected_crates`] follows that.
fn lock_members(lock: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let lock: DocumentMut = lock.parse().map_err(|e| format!("Cargo.lock: {e}"))?;
    let mut packages: BTreeMap<String, Vec<Locked>> = BTreeMap::new();
    let tables = lock.get("package").and_then(Item::as_array_of_tables);
    for table in tables.into_iter().flatten() {
        let text = |key: &str| table.get(key).and_then(Item::as_str).unwrap_or_default();
        let deps = table.get("dependencies").and_then(Item::as_array);
        packages
            .entry(text("name").to_string())
            .or_default()
            .push(Locked {
                identity: format!(
                    "{} {} {}",
                    text("version"),
                    text("source"),
                    text("checksum")
                ),
                deps: deps
                    .into_iter()
                    .flatten()
                    .filter_map(|d| d.as_str().map(str::to_string))
                    .collect(),
                third_party: table.contains_key("source"),
            });
    }
    let mut members = BTreeMap::new();
    for (name, versions) in &packages {
        for member in versions.iter().filter(|p| !p.third_party) {
            let mut found = BTreeMap::new();
            let mut stack: Vec<&str> = member.deps.iter().map(String::as_str).collect();
            while let Some(dep) = stack.pop() {
                // `name`, or `name version` when the lock holds several versions of it.
                let mut parts = dep.split(' ');
                let (dep_name, version) = (parts.next().unwrap_or_default(), parts.next());
                for package in packages.get(dep_name).into_iter().flatten() {
                    let this =
                        version.is_none_or(|v| package.identity.starts_with(&format!("{v} ")));
                    if !package.third_party || !this {
                        continue;
                    }
                    let key = format!("{dep_name} {}", package.identity);
                    if found.insert(key, dep_name.to_string()).is_none() {
                        stack.extend(package.deps.iter().map(String::as_str));
                    }
                }
            }
            members.insert(name.clone(), found);
        }
    }
    Ok(members)
}

/// What a TOML value says, without its layout, comments or key order.
fn meaning(item: &Item) -> String {
    if let Some(table) = item.as_table_like() {
        let mut entries: Vec<String> = table
            .iter()
            .map(|(key, item)| format!("{key:?}: {}", meaning(item)))
            .collect();
        entries.sort();
        format!("{{{}}}", entries.join(", "))
    } else if let Some(tables) = item.as_array_of_tables() {
        let each = tables.iter().map(|t| meaning(&Item::Table(t.clone())));
        format!("[{}]", each.collect::<Vec<_>>().join(", "))
    } else if let Some(array) = item.as_array() {
        let each = array.iter().map(|v| meaning(&Item::Value(v.clone())));
        format!("[{}]", each.collect::<Vec<_>>().join(", "))
    } else {
        format!(
            "{:?} {:?} {:?} {:?} {:?}",
            item.as_str(),
            item.as_integer(),
            item.as_float(),
            item.as_bool(),
            item.as_datetime().map(ToString::to_string)
        )
    }
}

/// The `[workspace.dependencies]` entries that differ between two workspace manifests, or `None`
/// when anything but those and the member list does.
fn changed_entries(old: &str, new: &str) -> Result<Option<BTreeSet<String>>, String> {
    let split = |text: &str| -> Result<(String, BTreeMap<String, String>), String> {
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
        let mut entries = BTreeMap::new();
        if let Some(workspace) = doc.get_mut("workspace").and_then(Item::as_table_like_mut) {
            workspace.remove("members");
            if let Some(deps) = workspace.remove("dependencies")
                && let Some(deps) = deps.as_table_like()
            {
                let each = deps.iter().map(|(name, i)| (name.to_string(), meaning(i)));
                entries.extend(each);
            }
        }
        Ok((meaning(doc.as_item()), entries))
    };
    let ((old_rest, old), (new_rest, new)) = (split(old)?, split(new)?);
    if old_rest != new_rest {
        return Ok(None);
    }
    let names = old.keys().chain(new.keys());
    Ok(Some(
        names
            .filter(|name| old.get(*name) != new.get(*name))
            .cloned()
            .collect(),
    ))
}

/// Whether [`READS`] lists one of `changed` for `member`.
fn listed(member: &str, changed: &[String]) -> bool {
    READS.iter().any(|(name, dir, end)| {
        *name == member
            && changed
                .iter()
                .any(|p| p.starts_with(dir) && p.ends_with(end))
    })
}

/// Whether a change to `path` gets the full check whatever crates it is in.
fn reaches_everything(path: &str) -> bool {
    path == "rust-toolchain.toml"
        || path == "engine/rust-toolchain.toml"
        || path.starts_with("engine/.cargo/")
        || THE_CHECK.iter().any(|check| path.starts_with(check))
}

/// The crates to test, or `None` for all of them.
pub fn select(workspace: &Path, base: &str) -> Result<Option<BTreeSet<String>>, String> {
    let repo = workspace.join("..");
    let members = members(workspace)?;
    let merge_base = git(&repo, &["merge-base", "HEAD", base])?;
    let merge_base = merge_base.trim();
    let before = |path: &str| git(&repo, &["show", &format!("{merge_base}:{path}")]);
    let changed = changed_paths(&repo, merge_base)?;
    if changed.iter().any(|path| reaches_everything(path)) {
        return Ok(None);
    }
    let mut hit = BTreeSet::new();
    let is_changed = |path: &str| changed.iter().any(|p| p == path);
    if is_changed("engine/Cargo.toml") || is_changed("engine/Cargo.lock") {
        let old = lock_members(&before("engine/Cargo.lock")?)?;
        let new = lock_members(&read(&workspace.join("Cargo.lock"))?)?;
        hit.extend(
            new.iter()
                .filter(|(name, packages)| old.get(*name) != Some(*packages))
                .map(|(name, _)| name.clone()),
        );
        let manifest = read(&workspace.join("Cargo.toml"))?;
        let Some(entries) = changed_entries(&before("engine/Cargo.toml")?, &manifest)? else {
            return Ok(None);
        };
        for member in &members {
            let text = read(&repo.join(&member.dir).join("Cargo.toml"))?;
            let direct = dependencies(&text).into_iter().map(|dep| dep.package);
            let through = new.get(&member.name).into_iter().flat_map(BTreeMap::values);
            if direct
                .chain(through.cloned())
                .any(|dep| entries.contains(&dep))
            {
                hit.insert(member.name.clone());
            }
        }
    }
    hit.extend(
        changed
            .iter()
            .flat_map(|path| owners_of(&members, path))
            .map(|m| m.name.clone()),
    );
    let mut only_tests = BTreeSet::new();
    for member in &members {
        let dir = repo.join(&member.dir);
        let mut texts = Vec::new();
        sources(&dir, &mut texts)?;
        let own = format!("{}/", member.dir);
        let names = |reads: &Reads| {
            changed
                .iter()
                .any(|path| !path.starts_with(&own) && reads.names(path))
        };
        if names(&built_in(&dir, &texts)?) {
            hit.insert(member.name.clone());
        } else if names(&Reads::of(texts)) || listed(&member.name, &changed) {
            only_tests.insert(member.name.clone());
        }
    }
    // xtask's tests check the whole repository: its docs, its manifests (BUILD-23) and every
    // crate's sources.
    if !changed.is_empty() {
        only_tests.insert("xtask".to_string());
    }
    let mut crates = affected_crates(&members, &hit);
    crates.append(&mut only_tests);
    Ok(Some(crates))
}

/// How a run names what it tested: `18 of 121 crates since origin/main`.
pub fn tested(workspace: &Path, base: &str, crates: &BTreeSet<String>) -> String {
    let all = members(workspace).map_or(0, |members| members.len());
    format!("{} of {all} crates since {base}", crates.len())
}

/// `xtask affected [--base <ref>]`: prints the crates `ci --affected` would test.
pub fn print(workspace: &Path, args: Vec<String>) -> Result<(), String> {
    let base = match args.as_slice() {
        [] => "origin/main",
        [flag, base] if flag == "--base" => base,
        _ => return Err(format!("usage: {USAGE}")),
    };
    match select(workspace, base)? {
        Some(crates) => {
            println!("{}", tested(workspace, base, &crates));
            for name in crates {
                println!("{name}");
            }
        }
        None => println!("every crate since {base}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_workspace_members_have_folders_and_edges() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let members = members(&workspace).unwrap();
        let of = |name: &str| members.iter().find(|m| m.name == name).unwrap();
        assert_eq!(of("euc_math").dir, "engine/crates/core/euc_math");
        assert!(of("xtask").deps.contains(&"euc_build".to_string()));
        let harness = "euc_verify_harness".to_string();
        assert!(of("xtask").dev_deps.contains(&harness));
        assert!(!of("xtask").deps.contains(&harness));
        // `euc_engine_mcp` takes `euc_package` with `features = ["tools"]`, the line the old
        // parse read as a rename to `tools` (BUILD-08, B1).
        assert!(of("euc_engine_mcp")
            .deps
            .contains(&"euc_package".to_string()));
        for (name, dir, _) in READS {
            assert!(!of(name).name.is_empty() && workspace.join("..").join(dir).is_dir());
        }
        for (name, starts) in STARTS {
            assert!(of(name).dev_deps.contains(&starts.to_string()), "{name}");
        }
        // Two crates' tests build the plugin, and one of the two lies around it.
        let hit = affected_crates(&members, &set(&["script_fixture_plugin"]));
        assert!(hit.contains("euc_script") && hit.contains("euc_engine_mcp"));
        let hit = affected_crates(&members, &set(&["euc_build"]));
        assert!(hit.contains("xtask") && hit.contains("euc_package"));
        assert!(!hit.contains("euc_math"));
    }

    #[test]
    fn the_check_and_the_toolchain_get_the_full_check() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for path in THE_CHECK {
            assert!(repo.join(path).exists(), "{path} has moved");
            assert!(reaches_everything(path));
        }
        assert!(reaches_everything("engine/ci/pre-merge.ron"));
        assert!(reaches_everything("engine/.cargo/config.toml"));
        assert!(!reaches_everything("engine/xtask/src/web.rs"));
        assert!(!reaches_everything("docs/agents.md"));
    }

    #[test]
    fn a_crate_reads_the_files_its_strings_name() {
        let reads = Reads::of([r#"
            const S: &str = include_str!("../../../../../docs/modules/a.settings.ron");
            // include_str!("../../../reviews/a.md")
            let gate = root.join("..").join("verify/gates");
            let page = format!("docs/guide/{name}.md");
            let part = "engine";
            let list = root.join("content");
        "#
        .to_string()]);
        for named in [
            "docs/modules/a.settings.ron",
            "verify/gates/engine.ron",
            "docs/guide/input.md",
            "engine/content/a.png",
        ] {
            assert!(reads.names(named), "{named}");
        }
        for other in [
            "docs/modules/b.settings.ron",
            "docs/modules/a.settings.ron.md",
            "reviews/a.md",
            "verify/baselines/a.json",
            "engine/xtask/src/main.rs",
        ] {
            assert!(!reads.names(other), "{other}");
        }
    }

    #[test]
    fn a_test_that_lists_folders_above_its_crate_reads_every_crate() {
        let climb = r#"let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");"#;
        let list = "for entry in std::fs::read_dir(dir) {}";
        let path = "engine/crates/world/euc_world/src/lib.rs";
        assert!(Reads::of([format!("{climb}\n{list}")]).names(path));
        assert!(!Reads::of([format!("{climb}\n{list}")]).names("docs/agents.md"));
        assert!(!Reads::of([climb.to_string(), list.to_string()]).names(path));
        assert!(!Reads::of([format!("let here = dir.join(\"..\");\n{list}")]).names(path));
    }

    #[test]
    fn what_is_built_into_a_crate_is_told_from_what_its_tests_read() {
        let text = r#"
            const S: &str = include_str!(
                "../../docs/a.settings.ron"
            );
            let guide = root.join("../../docs/guide");
        "#;
        let nowhere = Path::new("/nonexistent");
        let reads = built_in(nowhere, &[text.to_string()]).unwrap();
        assert!(reads.names("docs/a.settings.ron"));
        assert!(!reads.names("docs/guide/input.md"));
        assert!(Reads::of([text.to_string()]).names("docs/guide/input.md"));
    }

    #[test]
    fn a_crate_reads_another_crates_files_by_any_of_their_folders() {
        let of = |text: &str| Reads::of([format!("let p = {text:?};")]);
        let path = "engine/crates/gameplay/euc_narrative/tests/data/a.ron";
        assert!(of("../../gameplay/euc_narrative/tests/data/a.ron").names(path));
        assert!(of("../euc_narrative/tests/data").names(path));
        assert!(of("../../../crates").names(path));
        assert!(!of("../euc_quest/tests/data").names(path));
        // A crate that never leaves its folder reads nothing outside it.
        assert!(!of("engine/crates").names(path));
    }

    const LOCK: &str = r#"
[[package]]
name = "euc_a"
version = "0.1.0"
dependencies = ["euc_b", "one"]

[[package]]
name = "euc_b"
version = "0.1.0"
dependencies = ["two 2.0.0"]

[[package]]
name = "one"
version = "1.0.0"
source = "registry"
checksum = "1"
dependencies = ["three"]

[[package]]
name = "three"
version = "3.0.0"
source = "registry"
checksum = "3"

[[package]]
name = "two"
version = "1.0.0"
source = "registry"
checksum = "21"

[[package]]
name = "two"
version = "2.0.0"
source = "registry"
checksum = "22"
"#;

    #[test]
    fn a_changed_package_changes_the_members_that_lock_it() {
        let changed = |new: &str| -> BTreeSet<String> {
            let (old, new) = (lock_members(LOCK).unwrap(), lock_members(new).unwrap());
            let differ = new.iter().filter(|(name, p)| old.get(*name) != Some(*p));
            differ.map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(changed(LOCK), set(&[]));
        assert_eq!(
            changed(&LOCK.replace("checksum = \"3\"", "checksum = \"4\"")),
            set(&["euc_a"]),
            "through another package"
        );
        assert_eq!(changed(&LOCK.replace("\"22\"", "\"23\"")), set(&["euc_b"]));
        assert_eq!(
            changed(&LOCK.replace("\"21\"", "\"23\"")),
            set(&[]),
            "a version no member takes"
        );
    }

    #[test]
    fn a_workspace_manifest_reaches_everything_but_by_its_dependencies() {
        let old = r#"
[workspace]
members = ["a"]
[workspace.dependencies]
one = "1"
two = { version = "2", features = ["x"] }
[profile.dev]
opt-level = 0
"#;
        let entries = |new: &str| changed_entries(old, new).unwrap();
        assert_eq!(entries(old), Some(set(&[])));
        assert_eq!(
            entries(&old.replace("[\"a\"]", "[\"a\", \"b\"]")),
            Some(set(&[]))
        );
        assert_eq!(
            entries(&old.replace("[\"x\"]", "[\"y\"]")),
            Some(set(&["two"]))
        );
        assert_eq!(entries(&old.replace("level = 0", "level = 1")), None);
    }
}
