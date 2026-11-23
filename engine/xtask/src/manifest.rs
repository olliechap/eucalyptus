//! The dependencies a crate's `Cargo.toml` declares, for the checks that read manifests as text
//! (`ci --affected` and the side check). xtask has no TOML parser, so this reads the forms Cargo
//! accepts for a dependency one line at a time:
//!
//! - an entry in `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]` or the same
//!   under `[target.<spec>.…]`: `name = "1"`, `name = { … }`, or dotted keys such as
//!   `name.workspace = true`;
//! - a table of its own: `[dependencies.name]`, with or without a target;
//! - a rename, `package = "real"`, as a key of the inline table, a dotted key or a key of the
//!   dependency's table. Only there: a dependency whose own name contains `package` is not one.
//!
//! A test checks the result against `cargo metadata` for every crate in this workspace.

use std::collections::BTreeMap;

/// Which dependency table an entry is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
}

/// One dependency a manifest declares.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dep {
    /// The package depended on: the `package = "…"` rename when there is one, else the key.
    pub package: String,
    pub kind: DepKind,
}

/// Every dependency `manifest` declares, on any target, in order of package then kind, each
/// once.
pub fn dependencies(manifest: &str) -> Vec<Dep> {
    // (kind, key) -> the rename, if one was read.
    let mut found: BTreeMap<(DepKind, String), Option<String>> = BTreeMap::new();
    let mut section = Section::Other;
    // Open `[` and `{` of a value that runs over several lines, such as a features list.
    let mut depth = 0usize;
    for line in manifest.lines() {
        let line = strip_comment(line).trim();
        if depth > 0 {
            depth = nesting(line, depth);
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = Section::of(line);
            if let Section::Table(kind, key) = &section {
                found.entry((*kind, key.clone())).or_default();
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (path, value) = (key_path(key), value.trim());
        depth = nesting(value, 0);
        match &section {
            Section::Other => {}
            Section::Entries(kind) => {
                let Some((name, rest)) = path.split_first() else {
                    continue;
                };
                let rename = match rest {
                    [] => inline_package(value),
                    [sub] if sub == "package" => string(value),
                    _ => None,
                };
                let slot = found.entry((*kind, name.clone())).or_default();
                *slot = rename.or(slot.take());
            }
            Section::Table(kind, name) => {
                if path == ["package"] {
                    found.insert((*kind, name.clone()), string(value));
                }
            }
        }
    }
    let mut deps: Vec<Dep> = found
        .into_iter()
        .map(|((kind, key), rename)| Dep {
            package: rename.unwrap_or(key),
            kind,
        })
        .collect();
    deps.sort();
    deps.dedup();
    deps
}

/// What the lines under a `[header]` are.
enum Section {
    /// Dependency entries of one kind.
    Entries(DepKind),
    /// The keys of one dependency, `[dependencies.name]`.
    Table(DepKind, String),
    Other,
}

impl Section {
    fn of(header: &str) -> Self {
        let inner = header.trim_start_matches('[').trim_end_matches(']');
        let path = key_path(inner);
        // `[target.<spec>.dependencies]` reads as `[dependencies]` does.
        let path = match path.as_slice() {
            [target, _spec, rest @ ..] if target == "target" => rest,
            all => all,
        };
        let kind = match path.first().map(String::as_str) {
            Some("dependencies") => DepKind::Normal,
            Some("dev-dependencies") => DepKind::Dev,
            Some("build-dependencies") => DepKind::Build,
            _ => return Section::Other,
        };
        match &path[1..] {
            [] => Section::Entries(kind),
            [name] => Section::Table(kind, name.clone()),
            _ => Section::Other,
        }
    }
}

/// The parts of a dotted key, with quotes removed: `target.'cfg(unix)'.dependencies` is three.
fn key_path(key: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quote = None;
    for c in key.trim().chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => parts.last_mut().unwrap().push(c),
            (None, '"' | '\'') => quote = Some(c),
            (None, '.') => parts.push(String::new()),
            (None, c) if c.is_whitespace() => {}
            (None, c) => parts.last_mut().unwrap().push(c),
        }
    }
    parts
}

/// `line` without a trailing `# comment`. A `#` inside a string stays.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') => return &line[..at],
            _ => {}
        }
    }
    line
}

/// How many `[` and `{` are open after `text`, starting from `depth`. Brackets in strings do
/// not count.
fn nesting(text: &str, mut depth: usize) -> usize {
    let mut quote = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// The text of a string value: `"euc_math"` gives `euc_math`.
fn string(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches(',').trim();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = value.strip_prefix(quote)?.strip_suffix(quote)?;
    Some(inner.to_string())
}

/// The `package` key of an inline table, `{ package = "real", … }`. Keys are read at the
/// table's own level, so a `package` inside a string or a nested list is not one.
fn inline_package(value: &str) -> Option<String> {
    let inner = value
        .trim()
        .strip_prefix('{')?
        .trim_end()
        .strip_suffix('}')?;
    let mut fields = vec![String::new()];
    let (mut quote, mut depth) = (None, 0usize);
    for c in inner.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                fields.push(String::new());
                continue;
            }
            _ => {}
        }
        fields.last_mut().unwrap().push(c);
    }
    fields.iter().find_map(|field| {
        let (key, value) = field.split_once('=')?;
        (key_path(key) == ["package"]).then(|| string(value))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packages(manifest: &str, kind: DepKind) -> Vec<String> {
        dependencies(manifest)
            .into_iter()
            .filter(|dep| dep.kind == kind)
            .map(|dep| dep.package)
            .collect()
    }

    #[test]
    fn features_on_a_name_containing_package_are_not_a_rename() {
        // The line that lost `euc_engine_mcp`'s edge to `euc_package` (BUILD-08, B1).
        let manifest = r#"
[dependencies]
euc_package = { workspace = true, features = ["tools"] }
my_package_tools = { path = "../t", features = ["package"], default-features = false }
"#;
        assert_eq!(
            packages(manifest, DepKind::Normal),
            ["euc_package", "my_package_tools"]
        );
    }

    #[test]
    fn dotted_keys_name_the_dependency_once() {
        let manifest = r#"
[dependencies]
euc_math.workspace = true
euc_ecs.workspace = true
euc_ecs.features = ["tools"]
alias.package = "euc_kernel"
alias.path = "../kernel"
"#;
        assert_eq!(
            packages(manifest, DepKind::Normal),
            ["euc_ecs", "euc_kernel", "euc_math"]
        );
    }

    #[test]
    fn a_dependency_can_be_a_table_of_its_own() {
        let manifest = r#"
[dependencies.euc_math]
workspace = true
features = ["simd"]

[dev-dependencies.ecs]
package = "euc_ecs"
path = "../ecs"

[target.'cfg(windows)'.build-dependencies.euc_build]
workspace = true

[package.metadata.dependencies.euc_not]
workspace = true
"#;
        assert_eq!(packages(manifest, DepKind::Normal), ["euc_math"]);
        assert_eq!(packages(manifest, DepKind::Dev), ["euc_ecs"]);
        assert_eq!(packages(manifest, DepKind::Build), ["euc_build"]);
    }

    #[test]
    fn renames_are_read_where_cargo_reads_them() {
        let manifest = r#"
[dependencies]
renamed = { package = "euc_c", path = "../c" }
quoted = { "package" = 'euc_d' }
euc_e = { path = "../package", features = ["package = \"no\""] }
"#;
        assert_eq!(
            packages(manifest, DepKind::Normal),
            ["euc_c", "euc_d", "euc_e"]
        );
    }

    #[test]
    fn every_dependency_section_counts_and_nothing_else() {
        let manifest = r#"
[package]
name = "euc_a"
package = "not a dependency"

[dependencies]
euc_b = { workspace = true } # euc_comment = "1"
# euc_commented = "1"
euc_long = { workspace = true, features = [
    "one",
    "two = 2",
] }
euc_after = "1"

[dev-dependencies]
euc_d = { workspace = true }

[build-dependencies]
euc_g = "1"

[target.'cfg(target_os = "linux")'.dependencies]
euc_e = "1"

[target.x86_64-pc-windows-msvc.dev-dependencies]
euc_h = "1"

[workspace.dependencies]
euc_workspace = "1"

[features]
euc_f = []
"#;
        assert_eq!(
            packages(manifest, DepKind::Normal),
            ["euc_after", "euc_b", "euc_e", "euc_long"]
        );
        assert_eq!(packages(manifest, DepKind::Dev), ["euc_d", "euc_h"]);
        assert_eq!(packages(manifest, DepKind::Build), ["euc_g"]);
    }

    #[test]
    fn the_workspace_manifests_read_as_cargo_reads_them() {
        use crate::layers::{package_name, read, workspace_members};
        use std::collections::BTreeSet;
        use std::path::Path;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        // The members' own manifests, with no network (BUILD-23).
        let metadata = crate::server::local_metadata(&root).unwrap();
        let workspace = read(&root.join("Cargo.toml")).unwrap();
        let mut checked = 0;
        for member in workspace_members(&workspace) {
            let text = read(&root.join(&member).join("Cargo.toml")).unwrap();
            let name = package_name(&text).unwrap();
            let package = metadata["packages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["name"] == name.as_str() && p["source"].is_null())
                .unwrap_or_else(|| panic!("{name} is not in cargo metadata"));
            let cargo: BTreeSet<(String, DepKind)> = package["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|dep| {
                    let kind = match dep["kind"].as_str() {
                        None => DepKind::Normal,
                        Some("dev") => DepKind::Dev,
                        Some("build") => DepKind::Build,
                        Some(other) => panic!("{name}: dependency kind {other}"),
                    };
                    (dep["name"].as_str().unwrap().to_string(), kind)
                })
                .collect();
            let ours: BTreeSet<(String, DepKind)> = dependencies(&text)
                .into_iter()
                .map(|dep| (dep.package, dep.kind))
                .collect();
            assert_eq!(ours, cargo, "{member}/Cargo.toml");
            checked += 1;
        }
        assert!(checked >= 90, "{checked} manifests");
    }
}
