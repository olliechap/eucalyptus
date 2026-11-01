//! `xtask check-server`: no `shared` or `server` crate may pull window, GPU, audio-device,
//! gamepad or editor-UI code, or a `client` or `tool` workspace crate, into its normal
//! dependency closure.
//!
//! It reads `cargo metadata` once and resolves features itself. A `shared` crate is checked as a
//! server links it: with no features of its own, so a default feature that exists for clients
//! (`euc_platform`'s `window` and `gamepads`, `euc_input`'s `devices`) is not counted, while every
//! feature a dependency edge asks for is. A `server` crate is a server build, so it starts from
//! its default features. An optional dependency is followed only when a feature turns it on. Dev and
//! build dependencies never reach a server binary, so they are skipped. Target-specific
//! dependencies are followed for every target, so a crate that is clean here is clean on every
//! platform.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use serde_json::Value;

/// Packages a dedicated server must never link (README §7.1 rule 5: servers carry no window,
/// GPU, audio device, gamepad or editor UI code).
pub const FORBIDDEN: &[&str] = &["winit", "wgpu", "cpal", "gilrs", "egui"];

/// Lean builds: a workspace crate built with no default features, and the packages that build
/// must not link. A 2D client links the canvas, the UI, input, sound and settings, and none of
/// the 3D world stack (KERN-16). `euc_post` is not listed: the player settings' session locks
/// read its profile rules, and it links no other world crate. Neither the client nor the cook
/// links libopus without default features (AUD-12), or the mesh and scene importers and the
/// collider cook (KERN-18). The renderer reads cooked records from `euc_asset_format` and links
/// the pipeline only under `tools`, so its own row keeps the cook out of its normal build, and
/// the format crate's row keeps it free of cook and importer code (APIPE-21).
pub const LEAN: &[(&str, &[&str])] = &[
    (
        "euc_client",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
        ],
    ),
    (
        "euc_asset_pipeline",
        &[
            "opus",
            "opusic-sys",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
        ],
    ),
    (
        "euc_asset_format",
        &[
            "euc_asset_pipeline",
            "euc_asset_db",
            "euc_io",
            "image",
            "png",
            "exr",
            "ktx2",
            "zstd-sys",
            "gltf",
            "meshopt",
            "ufbx",
            "parry3d",
            "opus",
            "opusic-sys",
        ],
    ),
    (
        "euc_renderer",
        &[
            "euc_asset_pipeline",
            "euc_physics_cook",
            "gltf",
            "meshopt",
            "parry3d",
            "ufbx",
            "opus",
            "opusic-sys",
        ],
    ),
    // What a 2D top-down game builds on besides the client: top-down movement and the tilemap
    // link no 3D world and no Opus (KERN-16, AUD-12). Regression guards: the 2D starter lives in
    // its own repository and is proved by its own checks, not by these rows (MCP-18).
    (
        "euc_gameplay_topdown",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
        ],
    ),
    (
        "euc_tilemap",
        &[
            "euc_char_render",
            "euc_env_render",
            "euc_geometry",
            "euc_lighting",
            "euc_materials",
            "euc_physics",
            "euc_vfx",
            "euc_weather",
            "rapier3d",
            "opus",
            "opusic-sys",
        ],
    ),
];

/// Runs `cargo metadata` in the workspace and checks every shared and server crate, then the
/// lean builds. `Ok` carries the number of shared and server crates and of lean builds checked.
pub fn check_server(root: &Path) -> Result<(usize, usize), String> {
    let json = metadata(root)?;
    let servers = check_metadata(&json);
    let lean = check_lean(&json, LEAN);
    match (servers, lean) {
        (Ok(servers), Ok(lean)) => Ok((servers, lean)),
        (servers, lean) => Err([servers.err(), lean.err()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// Checks that each crate in `rules`, built with no default features, links none of its listed
/// packages, and that its own dev-dependencies turn on none of its features: `--all-targets`
/// builds them too, and Cargo unifies what they ask for into the crate, so a dev-dependency
/// back onto it with its defaults would make every no-default-features check a full build.
/// `Ok` carries the number of rules checked; `Err` lists one line per problem, with its path.
pub fn check_lean(json: &Value, rules: &[(&str, &[&str])]) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    for (crate_name, forbidden) in rules {
        let root = meta
            .members
            .iter()
            .find(|id| meta.packages[*id].name == *crate_name)
            .ok_or_else(|| format!("{crate_name} is not a workspace crate"))?;
        let parents = meta.closure(root, BTreeSet::new());
        for found in parents.keys() {
            let target = &meta.packages[found];
            if found != root && forbidden.contains(&target.name.as_str()) {
                errors.push(format!(
                    "{crate_name} without default features links {}: {}",
                    target.name,
                    meta.path(&parents, found).join(" -> ")
                ));
            }
        }
        let (parents, enabled) = meta.closure_with_dev(root);
        for (id, package) in parents.keys().map(|id| (id, &meta.packages[id])) {
            let edges = meta.active_edges(id, package, &enabled[id], id == root);
            for (target, features) in edges {
                // A feature that turns on nothing (`test-scene = []`) cannot widen the build, so
                // only features that enable a dependency or another feature count (APIPE-21).
                let widening: Vec<&String> = features
                    .iter()
                    .filter(|f| {
                        meta.packages[root]
                            .features
                            .get(*f)
                            .is_some_and(|on| !on.is_empty())
                    })
                    .collect();
                if target == *root && !widening.is_empty() {
                    let features: Vec<String> =
                        widening.iter().map(|f| format!("\"{f}\"")).collect();
                    let mut path = meta.path(&parents, id);
                    path.push(crate_name.to_string());
                    errors.push(format!(
                        "{crate_name} without default features has {} turned on by a \
                         dev-dependency: {}",
                        features.join(", "),
                        path.join(" -> ")
                    ));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(rules.len())
    } else {
        Err(errors.join("\n"))
    }
}

/// The parsed `cargo metadata` document of the workspace at `root`.
pub fn metadata(root: &Path) -> Result<Value, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = std::process::Command::new(cargo)
        .args(["metadata", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|err| format!("cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|err| format!("cargo metadata output: {err}"))
}

/// Every workspace crate a build of `package` with `features` (and its default features unless
/// `no_default_features`) links, the crate itself included, each with its `side` ("" when it
/// declares none). For BUILD-07's shipping check.
pub fn closure_sides(
    json: &Value,
    package: &str,
    features: &[String],
    no_default_features: bool,
) -> Result<Vec<(String, String)>, String> {
    let meta = Metadata::parse(json)?;
    let root = meta
        .members
        .iter()
        .find(|id| meta.packages[*id].name == package)
        .ok_or_else(|| format!("{package} is not a workspace crate"))?;
    let mut roots: BTreeSet<String> = features
        .iter()
        .filter_map(|f| match f.split_once('/') {
            Some((krate, name)) if krate == package => Some(name.to_string()),
            Some(_) => None,
            None => Some(f.clone()),
        })
        .collect();
    if !no_default_features {
        roots.insert("default".into());
    }
    Ok(meta
        .closure(root, roots)
        .keys()
        .filter(|id| meta.members.contains(id))
        .map(|id| {
            let package = &meta.packages[id];
            (
                package.name.clone(),
                package.side.clone().unwrap_or_default(),
            )
        })
        .collect())
}

/// Checks a parsed `cargo metadata` document. `Ok` carries the number of crates checked; `Err`
/// lists one line per crate and forbidden package, with the path from the crate to it.
pub fn check_metadata(json: &Value) -> Result<usize, String> {
    let meta = Metadata::parse(json)?;
    let mut errors = Vec::new();
    let mut checked = 0;
    for id in &meta.members {
        let package = &meta.packages[id];
        if !matches!(package.side.as_deref(), Some("shared" | "server")) {
            continue;
        }
        checked += 1;
        let roots = if package.side.as_deref() == Some("server") {
            BTreeSet::from(["default".to_string()])
        } else {
            BTreeSet::new()
        };
        let parents = meta.closure(id, roots);
        for found in parents.keys() {
            if found == id {
                continue;
            }
            let target = &meta.packages[found];
            let reason = if FORBIDDEN.contains(&target.name.as_str()) {
                "a forbidden package".to_string()
            } else if meta.members.contains(found)
                && matches!(target.side.as_deref(), Some("client" | "tool"))
            {
                format!("a {} crate", target.side.as_deref().unwrap_or_default())
            } else {
                continue;
            };
            errors.push(format!(
                "{} ({}) links {}, {reason}: {}",
                package.name,
                package.side.as_deref().unwrap_or_default(),
                target.name,
                meta.path(&parents, found).join(" -> ")
            ));
        }
    }
    if errors.is_empty() {
        Ok(checked)
    } else {
        Err(errors.join("\n"))
    }
}

struct Package {
    name: String,
    side: Option<String>,
    features: BTreeMap<String, Vec<String>>,
    deps: Vec<DepDecl>,
}

/// One normal-dependency or dev-dependency entry of a manifest.
struct DepDecl {
    /// A dev-dependency: built only for the package's own tests, examples and benches.
    dev: bool,
    /// The name features refer to it by: the rename if there is one.
    key: String,
    package: String,
    optional: bool,
    default_features: bool,
    features: Vec<String>,
}

/// Package id to the package that first pulled it in (`None` for the root).
type Parents = BTreeMap<String, Option<String>>;

struct Metadata {
    packages: BTreeMap<String, Package>,
    /// Package id to (package name, extern name) to resolved package id.
    resolved: BTreeMap<String, BTreeMap<(String, String), String>>,
    members: Vec<String>,
}

impl Metadata {
    fn parse(json: &Value) -> Result<Self, String> {
        let mut packages = BTreeMap::new();
        for package in array(json, "packages")? {
            let id = string(package, "id")?;
            let side = package
                .pointer("/metadata/euc/side")
                .and_then(Value::as_str)
                .map(str::to_string);
            let mut features = BTreeMap::new();
            if let Some(table) = package.get("features").and_then(Value::as_object) {
                for (name, entries) in table {
                    let entries = entries
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    features.insert(name.clone(), entries);
                }
            }
            let mut deps = Vec::new();
            for dep in array(package, "dependencies")? {
                // `null` is a normal dependency. "dev" and "build" never reach the binary; dev
                // edges are kept for the lean check's own-dev-dependency walk.
                let dev = match dep.get("kind").and_then(Value::as_str) {
                    None => false,
                    Some("dev") => true,
                    Some(_) => continue,
                };
                let name = string(dep, "name")?;
                let key = dep
                    .get("rename")
                    .and_then(Value::as_str)
                    .map_or_else(|| name.clone(), str::to_string);
                deps.push(DepDecl {
                    dev,
                    key,
                    package: name,
                    optional: dep.get("optional").and_then(Value::as_bool) == Some(true),
                    default_features: dep.get("uses_default_features").and_then(Value::as_bool)
                        != Some(false),
                    features: dep
                        .get("features")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default(),
                });
            }
            packages.insert(
                id,
                Package {
                    name: string(package, "name")?,
                    side,
                    features,
                    deps,
                },
            );
        }
        let mut resolved = BTreeMap::new();
        let nodes = json
            .get("resolve")
            .and_then(|resolve| resolve.get("nodes"))
            .and_then(Value::as_array)
            .ok_or("cargo metadata has no resolve graph")?;
        for node in nodes {
            let id = string(node, "id")?;
            let mut edges = BTreeMap::new();
            for dep in array(node, "deps")? {
                let pkg = string(dep, "pkg")?;
                let normal = array(dep, "dep_kinds")?.iter().any(|kind| {
                    kind.get("kind")
                        .is_none_or(|kind| kind.is_null() || kind == "dev")
                });
                let Some(target) = packages.get(&pkg).filter(|_| normal) else {
                    continue;
                };
                edges.insert((target.name.clone(), string(dep, "name")?), pkg);
            }
            resolved.insert(id, edges);
        }
        let members = array(json, "workspace_members")?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        Ok(Self {
            packages,
            resolved,
            members,
        })
    }

    /// Every package a build of `root` with `features` links, each with the package that first
    /// pulled it in.
    fn closure(&self, root: &str, features: BTreeSet<String>) -> Parents {
        self.walk(root, features, false).0
    }

    /// Every package a build of `root`'s own tests links with no features asked for: its
    /// dev-dependencies join, though theirs do not. Also gives the features each package ends
    /// up with.
    fn closure_with_dev(&self, root: &str) -> (Parents, BTreeMap<String, BTreeSet<String>>) {
        self.walk(root, BTreeSet::new(), true)
    }

    fn walk(
        &self,
        root: &str,
        features: BTreeSet<String>,
        root_dev: bool,
    ) -> (Parents, BTreeMap<String, BTreeSet<String>>) {
        let mut parents = BTreeMap::from([(root.to_string(), None)]);
        let mut enabled: BTreeMap<String, BTreeSet<String>> =
            BTreeMap::from([(root.to_string(), features)]);
        let mut queue = VecDeque::from([root.to_string()]);
        while let Some(id) = queue.pop_front() {
            let Some(package) = self.packages.get(&id) else {
                continue;
            };
            let dev = root_dev && id == root;
            for (target, features) in self.active_edges(&id, package, &enabled[&id], dev) {
                let first = !parents.contains_key(&target);
                if first {
                    parents.insert(target.clone(), Some(id.clone()));
                }
                let set = enabled.entry(target.clone()).or_default();
                let before = set.len();
                set.extend(features);
                // A first visit, or new features that may turn on more optional dependencies.
                if (first || set.len() != before) && !queue.contains(&target) {
                    queue.push_back(target);
                }
            }
        }
        (parents, enabled)
    }

    /// The dependencies `package` links with `requested` features on, its dev-dependencies too
    /// when `dev`, and the features it asks each of them for.
    fn active_edges(
        &self,
        id: &str,
        package: &Package,
        requested: &BTreeSet<String>,
        dev: bool,
    ) -> Vec<(String, BTreeSet<String>)> {
        let optional: BTreeSet<&str> = package
            .deps
            .iter()
            .filter(|dep| dep.optional)
            .map(|dep| dep.key.as_str())
            .collect();
        let explicit_dep_syntax = package
            .features
            .values()
            .flatten()
            .any(|entry| entry.starts_with("dep:"));
        let mut seen = BTreeSet::new();
        let mut on_deps = BTreeSet::new();
        let mut dep_features: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut weak = Vec::new();
        let mut stack: Vec<String> = requested.iter().cloned().collect();
        while let Some(feature) = stack.pop() {
            if !seen.insert(feature.clone()) {
                continue;
            }
            let Some(entries) = package.features.get(&feature) else {
                // An optional dependency's implicit feature, when no `dep:` entry hides it.
                if !explicit_dep_syntax && optional.contains(feature.as_str()) {
                    on_deps.insert(feature);
                }
                continue;
            };
            for entry in entries {
                if let Some(dep) = entry.strip_prefix("dep:") {
                    on_deps.insert(dep.to_string());
                } else if let Some((dep, feat)) = entry.split_once("?/") {
                    weak.push((dep.to_string(), feat.to_string()));
                } else if let Some((dep, feat)) = entry.split_once('/') {
                    if optional.contains(dep) {
                        on_deps.insert(dep.to_string());
                    }
                    dep_features
                        .entry(dep.to_string())
                        .or_default()
                        .insert(feat.to_string());
                } else {
                    stack.push(entry.clone());
                }
            }
        }
        for (dep, feat) in weak {
            if on_deps.contains(&dep) || !optional.contains(dep.as_str()) {
                dep_features.entry(dep).or_default().insert(feat);
            }
        }
        let edges = self.resolved.get(id);
        let mut out = Vec::new();
        for dep in &package.deps {
            if (dep.dev && !dev) || (dep.optional && !on_deps.contains(&dep.key)) {
                continue;
            }
            let extern_name = dep.key.replace('-', "_");
            let Some(target) = edges.and_then(|edges| {
                edges
                    .get(&(dep.package.clone(), extern_name))
                    .or_else(|| edges.get(&(dep.package.clone(), dep.key.clone())))
            }) else {
                // Not in the resolve graph: no build of the workspace turns it on.
                continue;
            };
            let mut features: BTreeSet<String> = dep.features.iter().cloned().collect();
            if dep.default_features {
                features.insert("default".to_string());
            }
            if let Some(extra) = dep_features.get(&dep.key) {
                features.extend(extra.iter().cloned());
            }
            out.push((target.clone(), features));
        }
        out
    }

    /// Package names from the root to `id`.
    fn path(&self, parents: &Parents, id: &str) -> Vec<String> {
        let mut path = vec![self.packages[id].name.clone()];
        let mut at = id.to_string();
        while let Some(Some(parent)) = parents.get(&at) {
            path.push(self.packages[parent].name.clone());
            at = parent.clone();
        }
        path.reverse();
        path
    }
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("cargo metadata: no `{key}` array"))
}

fn string(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("cargo metadata: no `{key}` string"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A dependency entry: (package, optional, default features, features asked for).
    type Dep<'a> = (&'a str, bool, bool, &'a [&'a str]);

    struct Fixture {
        packages: Vec<Value>,
        nodes: Vec<Value>,
        members: Vec<String>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                packages: Vec::new(),
                nodes: Vec::new(),
                members: Vec::new(),
            }
        }

        fn add(
            &mut self,
            name: &str,
            side: Option<&str>,
            features: Value,
            deps: &[Dep],
            dev: &[&str],
        ) -> &mut Self {
            let mut entries: Vec<Value> = deps
                .iter()
                .map(|(dep, optional, default, feats)| {
                    json!({"name": dep, "kind": null, "rename": null, "optional": optional,
                           "uses_default_features": default, "features": feats, "target": null})
                })
                .collect();
            entries.extend(dev.iter().map(|dep| {
                json!({"name": dep, "kind": "dev", "rename": null, "optional": false,
                       "uses_default_features": true, "features": [], "target": null})
            }));
            let mut metadata = json!(null);
            if let Some(side) = side {
                metadata = json!({"euc": {"side": side, "ships": true}});
                self.members.push(format!("{name}#0.1.0"));
            }
            self.packages.push(json!({
                "id": format!("{name}#0.1.0"), "name": name, "features": features,
                "dependencies": entries, "metadata": metadata,
            }));
            let resolve_deps: Vec<Value> = deps
                .iter()
                .map(|(dep, ..)| (dep, json!(null)))
                .chain(dev.iter().map(|dep| (dep, json!("dev"))))
                .map(|(dep, kind)| {
                    json!({"name": dep, "pkg": format!("{dep}#0.1.0"),
                           "dep_kinds": [{"kind": kind, "target": null}]})
                })
                .collect();
            self.nodes
                .push(json!({"id": format!("{name}#0.1.0"), "deps": resolve_deps}));
            self
        }

        /// A dev-dependency of `name` on `dep` that asks for `features` (and its defaults
        /// unless `default` is false).
        fn dev_dep(
            &mut self,
            name: &str,
            dep: &str,
            default: bool,
            features: &[&str],
        ) -> &mut Self {
            let id = format!("{name}#0.1.0");
            let package = self.packages.iter_mut().find(|p| p["id"] == id).unwrap();
            package["dependencies"].as_array_mut().unwrap().push(json!({
                "name": dep, "kind": "dev", "rename": null, "optional": false,
                "uses_default_features": default, "features": features, "target": null}));
            let node = self.nodes.iter_mut().find(|n| n["id"] == id).unwrap();
            node["deps"].as_array_mut().unwrap().push(json!({
                "name": dep, "pkg": format!("{dep}#0.1.0"),
                "dep_kinds": [{"kind": "dev", "target": null}]}));
            self
        }

        fn json(&self) -> Value {
            json!({"packages": self.packages, "resolve": {"nodes": self.nodes},
                   "workspace_members": self.members})
        }
    }

    /// A platform crate whose window support is an optional winit.
    fn workspace(platform_default: bool, platform_features: &[&str]) -> Value {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_transport",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, platform_default, platform_features)],
                &["euc_editor"],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"default": ["window"], "window": ["dep:winit"]}),
                &[("winit", true, true, &[]), ("libloading", false, true, &[])],
                &[],
            )
            .add(
                "winit",
                None,
                json!({"default": []}),
                &[("raw-window-handle", false, true, &[])],
                &[],
            )
            .add("raw-window-handle", None, json!({}), &[], &[])
            .add("libloading", None, json!({}), &[], &[])
            .add(
                "euc_editor",
                Some("tool"),
                json!({}),
                &[("euc_platform", false, true, &["window"])],
                &[],
            );
        fixture.json()
    }

    #[test]
    fn a_shared_crate_that_reaches_winit_reports_the_path() {
        // Transport takes platform's default features, which turn winit on.
        let err = check_metadata(&workspace(true, &[])).unwrap_err();
        assert_eq!(
            err,
            "euc_transport (shared) links winit, a forbidden package: euc_transport -> euc_platform -> winit"
        );
    }

    #[test]
    fn an_edge_that_asks_for_the_feature_turns_the_dependency_on() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_platform", false, false, &["window"])],
                &[],
            )
            .add(
                "euc_platform",
                Some("shared"),
                json!({"window": ["dep:winit"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert!(err.contains("euc_sim -> euc_platform -> winit"), "{err}");
    }

    #[test]
    fn a_clean_workspace_passes() {
        // Default features are off on the shared edge, so platform's client-only `window`
        // default is not counted; the tool crate turns `window` on only for itself, and the
        // dev-dependency on it does not count.
        assert_eq!(check_metadata(&workspace(false, &[])), Ok(2));
    }

    #[test]
    fn a_shared_crate_that_links_a_client_crate_fails() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_mid", false, true, &[])],
                &[],
            )
            .add(
                "euc_mid",
                None,
                json!({"default": ["draw"], "draw": ["euc_render/fast"]}),
                &[("euc_render", true, false, &[])],
                &[],
            )
            .add("euc_render", Some("client"), json!({"fast": []}), &[], &[]);
        let err = check_metadata(&fixture.json()).unwrap_err();
        assert_eq!(
            err,
            "euc_sim (shared) links euc_render, a client crate: euc_sim -> euc_mid -> euc_render"
        );
    }

    #[test]
    fn closure_sides_lists_the_workspace_crates_a_build_links() {
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_sim",
                Some("shared"),
                json!({}),
                &[("euc_mid", false, true, &[])],
                &[],
            )
            .add(
                "euc_mid",
                None,
                json!({"default": ["draw"], "draw": ["euc_render/fast"]}),
                &[("euc_render", true, false, &[])],
                &[],
            )
            .add("euc_render", Some("client"), json!({"fast": []}), &[], &[]);
        let sides = closure_sides(&fixture.json(), "euc_sim", &[], false).unwrap();
        assert_eq!(
            sides,
            [
                ("euc_render".to_string(), "client".to_string()),
                ("euc_sim".to_string(), "shared".to_string())
            ]
        );
        let server = euc_build::BuildProfile {
            packages: vec!["euc_sim".into()],
            ..euc_build::BuildProfile::get(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
                "server-ship",
            )
            .unwrap()
        };
        let err = server.check_closure(&sides).unwrap_err();
        assert!(err.contains("euc_render (client)"), "{err}");
        assert!(closure_sides(&fixture.json(), "euc_nope", &[], false).is_err());
    }

    #[test]
    fn weak_and_implicit_features_follow_cargo() {
        // A server crate is a server build, so its default features count.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_dedicated",
                Some("server"),
                json!({"default": ["serde"], "serde": ["winit?/serde"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({"serde": []}), &[], &[]);
        // `winit?/serde` does not turn winit on.
        assert_eq!(check_metadata(&fixture.json()), Ok(1));
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_dedicated",
                Some("server"),
                json!({"default": ["winit"]}),
                &[("winit", true, true, &[])],
                &[],
            )
            .add("winit", None, json!({}), &[], &[]);
        // An optional dependency's implicit feature does.
        assert_eq!(
            check_metadata(&fixture.json()),
            Err(
                "euc_dedicated (server) links winit, a forbidden package: euc_dedicated -> winit"
                    .into()
            )
        );
    }

    #[test]
    fn the_workspace_has_no_server_violations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let (checked, lean) = check_server(&root).unwrap();
        assert!(checked > 20, "only {checked} shared crates");
        assert_eq!(lean, LEAN.len());
    }

    /// A client whose 3D features are optional behind a default `world` feature.
    fn client_workspace(world_default: bool) -> Value {
        let mut fixture = Fixture::new();
        let features = if world_default {
            json!({"default": ["world"], "world": ["dep:euc_lighting"]})
        } else {
            json!({"world": ["dep:euc_lighting"]})
        };
        fixture
            .add(
                "euc_client",
                Some("client"),
                features,
                &[
                    ("euc_lighting", true, true, &[]),
                    ("euc_renderer", false, true, &[]),
                ],
                &[],
            )
            .add(
                "euc_lighting",
                Some("client"),
                json!({}),
                &[("rapier3d", false, true, &[])],
                &[],
            )
            .add("euc_renderer", Some("client"), json!({}), &[], &[])
            .add("rapier3d", None, json!({}), &[], &[]);
        fixture.json()
    }

    #[test]
    fn a_lean_build_without_default_features_links_nothing_forbidden() {
        let rules: &[(&str, &[&str])] = &[("euc_client", &["euc_lighting", "rapier3d"])];
        assert_eq!(check_lean(&client_workspace(true), rules), Ok(1));
    }

    #[test]
    fn a_lean_build_reports_the_path_to_what_it_must_not_link() {
        // `world` is no longer optional: the lighting edge is always on.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({}),
                &[("euc_lighting", false, true, &[])],
                &[],
            )
            .add(
                "euc_lighting",
                Some("client"),
                json!({}),
                &[("rapier3d", false, true, &[])],
                &[],
            )
            .add("rapier3d", None, json!({}), &[], &[]);
        let rules: &[(&str, &[&str])] = &[("euc_client", &["rapier3d"])];
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_client without default features links rapier3d: euc_client -> euc_lighting -> rapier3d"
        );
        // The default build may link it.
        assert_eq!(check_lean(&client_workspace(false), rules), Ok(1));
    }

    #[test]
    fn a_lean_build_fails_when_its_own_dev_dependencies_turn_a_feature_on() {
        let rules: &[(&str, &[&str])] = &[("euc_client", &["euc_lighting", "rapier3d"])];
        // A test helper that reaches the client with its defaults, and a self-dev-dependency
        // that asks for `world`: either makes `--all-targets` build the 3D stack.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"default": ["world"], "world": ["dep:euc_lighting"]}),
                &[("euc_lighting", true, true, &[])],
                &["euc_helper"],
            )
            .add(
                "euc_helper",
                Some("tool"),
                json!({}),
                &[("euc_client", false, true, &[])],
                &[],
            )
            .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_client without default features has \"default\" turned on by a \
             dev-dependency: euc_client -> euc_helper -> euc_client"
        );
        let mut json = client_workspace(true);
        let mut fixture = Fixture {
            packages: json["packages"].as_array().unwrap().clone(),
            nodes: json["resolve"]["nodes"].as_array().unwrap().clone(),
            members: vec!["euc_client#0.1.0".into()],
        };
        fixture.dev_dep("euc_client", "euc_client", true, &["world"]);
        json = fixture.json();
        assert_eq!(
            check_lean(&json, rules).unwrap_err(),
            "euc_client without default features has \"default\", \"world\" turned on by a \
             dev-dependency: euc_client -> euc_client"
        );
        // A dev-dependency that asks for none of the client's features is fine.
        let mut fixture = Fixture::new();
        fixture
            .add(
                "euc_client",
                Some("client"),
                json!({"default": ["world"], "world": ["dep:euc_lighting"]}),
                &[("euc_lighting", true, true, &[])],
                &[],
            )
            .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        fixture.dev_dep("euc_client", "euc_client", false, &[]);
        assert_eq!(check_lean(&fixture.json(), rules), Ok(1));
    }

    #[test]
    fn a_dev_dependency_feature_that_enables_nothing_passes() {
        let rules: &[(&str, &[&str])] = &[("euc_renderer", &["euc_lighting"])];
        let renderer = |fixture: &mut Fixture| {
            fixture
                .add(
                    "euc_renderer",
                    Some("client"),
                    json!({"test-scene": [], "tools": ["dep:euc_lighting", "test-scene"]}),
                    &[("euc_lighting", true, true, &[])],
                    &[],
                )
                .add("euc_lighting", Some("client"), json!({}), &[], &[]);
        };
        // `test-scene = []` turns on nothing, so a self-dev-dependency that asks for it passes.
        let mut fixture = Fixture::new();
        renderer(&mut fixture);
        fixture.dev_dep("euc_renderer", "euc_renderer", false, &["test-scene"]);
        assert_eq!(check_lean(&fixture.json(), rules), Ok(1));
        // `tools` turns on a dependency and another feature, so asking for it still fails.
        let mut fixture = Fixture::new();
        renderer(&mut fixture);
        fixture.dev_dep("euc_renderer", "euc_renderer", false, &["tools"]);
        assert_eq!(
            check_lean(&fixture.json(), rules).unwrap_err(),
            "euc_renderer without default features has \"tools\" turned on by a \
             dev-dependency: euc_renderer -> euc_renderer"
        );
    }
}
