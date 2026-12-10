//! `xtask check-feature-tests` (BUILD-37): every `[[test]]` target with `required-features` is
//! run by some step of `ci/pre-merge.ron`. Cargo skips such a target, silently, in a run that
//! does not turn its features on, so a feature-gated test (TELE-23's `net_host`) could be
//! compiled by a clippy step and never run. Bins and examples are allowed: they are built, not
//! run.
//!
//! The targets come from `cargo metadata`, so a new one is covered with nothing to register. A
//! `Cargo(["test", ...])` step runs a target when it selects the target's package (`-p`, every
//! member with `--workspace`, or the workspace's default members with neither), selects the
//! target (no target flag or `--tests`, `--all-targets` for a target that is not `test = false`;
//! `--test <name>` for any) and turns on every required feature. A step's features are the
//! selected packages' defaults (unless `--no-default-features`), its `--features` (bare with one
//! `-p`, or `package/feature`), or all with `--all-features`, then unified as cargo's resolver 2
//! does: each member the step builds turns on what its dependencies and its feature lists
//! (`dep:x`, `x/f`, `x?/f`, an optional dependency's implicit feature) ask of other members, to
//! a fixed point. Dev-dependencies count only for a selected package; build-dependencies never
//! (their features stay in the host build); a platform-specific dependency only when its cfg is
//! one that holds on every host ci runs on ([`NATIVE_CFGS`]).
//!
//! The check fails closed. A step with an argument it does not model (`--no-run`, `--exclude`,
//! anything after `--`, `--flag=value` and `-pNAME` forms, `--manifest-path`, `--target`, and
//! any other) counts for nothing, and the failure names it. So does a step with no `-p` or
//! `--workspace` when the metadata names no default members. What the model leaves out errs
//! toward failing: bare `--features` with several `-p`, a `pkg/feat` for a package the step
//! does not select, a `dep/feat` in `required-features`, `-p` globs and Xtask steps are not
//! counted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

/// The platform cfgs of a dependency that hold on every host ci runs on (Linux, macOS and
/// Windows, natively), so the dependency unifies there as an unconditional one would.
pub const NATIVE_CFGS: &[&str] = &[
    r#"cfg(not(target_arch = "wasm32"))"#,
    r#"cfg(not(target_family = "wasm"))"#,
];

/// Arguments that change nothing the check models.
const NEUTRAL: &[&str] = &[
    "--release",
    "-q",
    "--quiet",
    "-v",
    "--verbose",
    "--locked",
    "--offline",
    "--frozen",
];

/// A feature-gated test target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatedTest {
    pub package: String,
    pub name: String,
    pub required: Vec<String>,
    /// `test = true`, the default: a plain run or `--tests` runs it. With `test = false` only
    /// `--test <name>` does.
    pub tested_by_default: bool,
}

/// One workspace member, as the check needs it.
#[derive(Clone, Debug, Default)]
pub struct Member {
    pub name: String,
    /// Each feature and what it turns on.
    pub features: Vec<(String, Vec<String>)>,
    /// Its dependencies on other workspace members that unify into a native test build.
    pub deps: Vec<Dep>,
}

/// A dependency on a workspace member.
#[derive(Clone, Debug, Default)]
pub struct Dep {
    /// The member's package name.
    pub package: String,
    /// The name its features refer to it by: the rename, or the package name.
    pub key: String,
    pub optional: bool,
    /// A dev-dependency, built only for a package whose tests run.
    pub dev: bool,
    pub default: bool,
    pub features: Vec<String>,
}

/// The workspace as the check reads it from `cargo metadata`.
#[derive(Clone, Debug, Default)]
pub struct Workspace {
    pub members: Vec<Member>,
    pub tests: Vec<GatedTest>,
    /// The members a step with no `-p` or `--workspace` runs; `None` when the metadata does not
    /// say.
    pub default_members: Option<Vec<String>>,
}

/// The workspace from a `cargo metadata --no-deps` document.
pub fn read(metadata: &Value) -> Workspace {
    let packages = metadata["packages"].as_array().cloned().unwrap_or_default();
    let names: BTreeSet<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();
    let members: Vec<Member> = packages
        .iter()
        .map(|p| Member {
            name: p["name"].as_str().unwrap_or_default().to_string(),
            features: p["features"]
                .as_object()
                .map(|f| {
                    f.iter()
                        .map(|(k, v)| (k.clone(), strings(v)))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            deps: p["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["kind"].as_str() != Some("build"))
                .filter(|d| {
                    d["target"]
                        .as_str()
                        .is_none_or(|cfg| NATIVE_CFGS.contains(&cfg))
                })
                .filter_map(|d| {
                    let package = d["name"].as_str()?;
                    names.contains(package).then(|| Dep {
                        package: package.to_string(),
                        key: d["rename"].as_str().unwrap_or(package).to_string(),
                        optional: d["optional"].as_bool() == Some(true),
                        dev: d["kind"].as_str() == Some("dev"),
                        default: d["uses_default_features"].as_bool() != Some(false),
                        features: strings(&d["features"]),
                    })
                })
                .collect(),
        })
        .collect();
    let mut tests = Vec::new();
    for p in &packages {
        for target in p["targets"].as_array().into_iter().flatten() {
            let is_test = target["kind"]
                .as_array()
                .is_some_and(|k| k.iter().any(|k| k == "test"));
            let required = strings(&target["required-features"]);
            if is_test && !required.is_empty() {
                tests.push(GatedTest {
                    package: p["name"].as_str().unwrap_or_default().to_string(),
                    name: target["name"].as_str().unwrap_or_default().to_string(),
                    required,
                    tested_by_default: target["test"].as_bool() != Some(false),
                });
            }
        }
    }
    tests.sort_by(|a, b| (&a.package, &a.name).cmp(&(&b.package, &b.name)));
    let default_members = metadata["workspace_default_members"].as_array().map(|ids| {
        ids.iter()
            .filter_map(|id| {
                let id = id.as_str()?;
                packages
                    .iter()
                    .find(|p| p["id"].as_str() == Some(id))
                    .and_then(|p| p["name"].as_str())
                    .map(str::to_string)
            })
            .collect()
    });
    Workspace {
        members,
        tests,
        default_members,
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}

/// What one `cargo test` step selects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TestStep {
    /// The packages the step tests.
    packages: Vec<String>,
    features: Vec<String>,
    all_features: bool,
    no_default: bool,
    /// `None`: every target a plain run tests. `Some(names)`: only those `--test` targets.
    targets: Option<Vec<String>>,
}

impl TestStep {
    /// `Ok(None)` for a cargo step that is not `test` or runs no test target (`--lib`, `--doc`
    /// alone); `Err` naming the argument for a step the check does not model, which then counts
    /// for nothing.
    fn parse(args: &[String], ws: &Workspace) -> Result<Option<Self>, String> {
        if args.first().map(String::as_str) != Some("test") {
            return Ok(None);
        }
        let mut step = TestStep::default();
        let mut named = Vec::new();
        let mut workspace = false;
        let mut all_tests = false;
        let mut other_target = false;
        let mut args = args[1..].iter();
        let value = |flag: &str, next: Option<&String>| {
            next.cloned()
                .ok_or_else(|| format!("`{flag}` has no value"))
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-p" | "--package" => step.packages.push(value(arg, args.next())?),
                "--workspace" | "--all" => workspace = true,
                "--features" | "-F" => step.features.extend(
                    value(arg, args.next())?
                        .split([',', ' '])
                        .filter(|f| !f.is_empty())
                        .map(str::to_string),
                ),
                "--all-features" => step.all_features = true,
                "--no-default-features" => step.no_default = true,
                "--test" => named.push(value(arg, args.next())?),
                "--tests" | "--all-targets" => all_tests = true,
                "--lib" | "--bins" | "--examples" | "--benches" | "--doc" => other_target = true,
                neutral if NEUTRAL.contains(&neutral) => {}
                other => return Err(format!("`{other}`")),
            }
        }
        step.packages = match (step.packages.is_empty(), workspace) {
            (false, false) => step.packages,
            (false, true) => {
                return Err("`--workspace` with `-p`".into());
            }
            (true, true) => ws.members.iter().map(|m| m.name.clone()).collect(),
            (true, false) => ws.default_members.clone().ok_or_else(|| {
                "no `-p` or `--workspace`, and the metadata names no default members".to_string()
            })?,
        };
        step.targets = if all_tests || (named.is_empty() && !other_target) {
            None
        } else if named.is_empty() {
            return Ok(None);
        } else {
            Some(named)
        };
        Ok(Some(step))
    }

    /// The features this step turns on in each member it builds, as cargo's resolver unifies
    /// them: the selected packages' own, then what each built member's dependencies and feature
    /// lists ask of the members it depends on, to a fixed point.
    fn resolve(&self, members: &[Member]) -> BTreeMap<String, BTreeSet<String>> {
        let selected: Vec<&Member> = members
            .iter()
            .filter(|m| self.packages.contains(&m.name))
            .collect();
        let mut on: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let alone = selected.len() <= 1;
        for member in &selected {
            let set = on.entry(member.name.clone()).or_default();
            if self.all_features {
                set.extend(member.features.iter().map(|(name, _)| name.clone()));
            }
            if !self.no_default {
                set.insert("default".to_string());
            }
            for feature in &self.features {
                match feature.split_once('/') {
                    Some((package, f)) if package == member.name => {
                        set.insert(f.to_string());
                    }
                    None if alone => {
                        set.insert(feature.clone());
                    }
                    _ => {}
                }
            }
        }
        loop {
            let mut asks: Vec<(String, Option<String>)> = Vec::new();
            for member in members {
                let Some(set) = on.get(&member.name) else {
                    continue;
                };
                let closed = close(member, set);
                let is_selected = selected.iter().any(|m| m.name == member.name);
                let entries: Vec<&String> = member
                    .features
                    .iter()
                    .filter(|(name, _)| closed.contains(name))
                    .flat_map(|(_, enables)| enables)
                    .collect();
                for dep in &member.deps {
                    if dep.dev && !is_selected {
                        continue;
                    }
                    let strong = format!("{}/", dep.key);
                    let weak = format!("{}?/", dep.key);
                    let enabled = !dep.optional
                        || closed.contains(&dep.key)
                        || entries
                            .iter()
                            .any(|e| **e == format!("dep:{}", dep.key) || e.starts_with(&strong));
                    if !enabled {
                        continue;
                    }
                    asks.push((dep.package.clone(), None));
                    if dep.default {
                        asks.push((dep.package.clone(), Some("default".into())));
                    }
                    for f in &dep.features {
                        asks.push((dep.package.clone(), Some(f.clone())));
                    }
                    for e in &entries {
                        if let Some(f) = e.strip_prefix(&strong).or_else(|| e.strip_prefix(&weak)) {
                            asks.push((dep.package.clone(), Some(f.to_string())));
                        }
                    }
                }
                on.insert(member.name.clone(), closed);
            }
            let mut changed = false;
            for (package, feature) in asks {
                let set = on.entry(package).or_insert_with(|| {
                    changed = true;
                    BTreeSet::new()
                });
                if let Some(feature) = feature
                    && set.insert(feature)
                {
                    changed = true;
                }
            }
            if !changed {
                return on;
            }
        }
    }

    fn runs(&self, test: &GatedTest, on: &BTreeMap<String, BTreeSet<String>>) -> bool {
        if !self.packages.contains(&test.package) {
            return false;
        }
        let selected = match &self.targets {
            None => test.tested_by_default,
            Some(names) => names.contains(&test.name),
        };
        selected
            && on
                .get(&test.package)
                .is_some_and(|set| test.required.iter().all(|f| set.contains(f)))
    }
}

/// `set` closed over `member`'s own feature lists.
fn close(member: &Member, set: &BTreeSet<String>) -> BTreeSet<String> {
    let mut on = set.clone();
    let mut queue: Vec<String> = on.iter().cloned().collect();
    while let Some(feature) = queue.pop() {
        let Some((_, enables)) = member.features.iter().find(|(name, _)| *name == feature) else {
            continue;
        };
        for e in enables {
            if e.contains('/') || e.starts_with("dep:") {
                continue;
            }
            if on.insert(e.clone()) {
                queue.push(e.clone());
            }
        }
    }
    on
}

/// What the check found: the gated targets no step runs, each as `package --test name (needs
/// features)`, and the steps it did not count, each with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Finding {
    pub unrun: Vec<String>,
    pub uncounted: Vec<String>,
}

/// The check over `ws` and the pipeline's cargo steps, `(name, args)`.
pub fn find(ws: &Workspace, steps: &[(String, Vec<String>)]) -> Finding {
    let mut uncounted = Vec::new();
    let mut parsed = Vec::new();
    for (name, args) in steps {
        match TestStep::parse(args, ws) {
            Ok(Some(step)) => {
                let on = step.resolve(&ws.members);
                parsed.push((step, on));
            }
            Ok(None) => {}
            Err(why) => uncounted.push(format!("{name}: {why}")),
        }
    }
    let unrun = ws
        .tests
        .iter()
        .filter(|test| !parsed.iter().any(|(step, on)| step.runs(test, on)))
        .map(|test| {
            format!(
                "{} --test {} (needs {})",
                test.package,
                test.name,
                test.required.join(", ")
            )
        })
        .collect();
    Finding { unrun, uncounted }
}

/// The check over the workspace at `root` and its pre-merge pipeline.
pub fn check(root: &Path) -> Result<String, String> {
    use euc_build::{CiPipeline, CiStep, PRE_MERGE};
    let pipeline = CiPipeline::load(root, PRE_MERGE)?;
    let steps: Vec<(String, Vec<String>)> = pipeline
        .steps
        .iter()
        .filter_map(|step| match &step.step {
            CiStep::Cargo(args) => Some((step.name.clone(), args.clone())),
            _ => None,
        })
        .collect();
    let ws = read(&crate::server::local_metadata(root)?);
    let finding = find(&ws, &steps);
    let uncounted = if finding.uncounted.is_empty() {
        String::new()
    } else {
        format!(
            "\nsteps not counted, since the check does not model an argument (it fails closed):\n  {}",
            finding.uncounted.join("\n  ")
        )
    };
    if finding.unrun.is_empty() {
        Ok(format!(
            "feature-gated tests check ok: {} test targets with required features, each run by a step of {PRE_MERGE}{uncounted}",
            ws.tests.len()
        ))
    } else {
        Err(format!(
            "{} feature-gated test targets are run by no step of {PRE_MERGE}; add a step that runs each with its features (BUILD-37):\n  {}{uncounted}",
            finding.unrun.len(),
            finding.unrun.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn package(name: &str, features: Value, deps: Value, targets: Value) -> Value {
        json!({ "id": format!("{name} 0.1.0"), "name": name, "features": features, "dependencies": deps, "targets": targets })
    }

    fn dep(name: &str, features: &[&str]) -> Value {
        json!({ "name": name, "features": features, "uses_default_features": true, "kind": null, "optional": false, "target": null })
    }

    fn with(mut dep: Value, key: &str, value: Value) -> Value {
        dep[key] = value;
        dep
    }

    fn test(name: &str, required: &[&str]) -> Value {
        json!({ "name": name, "kind": ["test"], "required-features": required })
    }

    /// `tele`: a default `std`, `net` (which turns on `wire`), `extra`; a test needing each, a
    /// gated bin and an ungated test. `user` depends on `tele` with `extra`.
    fn tele() -> Value {
        package(
            "tele",
            json!({ "default": ["std"], "std": [], "net": ["wire", "dep:ureq"], "wire": [], "extra": [] }),
            json!([]),
            json!([
                { "name": "tele", "kind": ["lib"] },
                test("net_adapters", &["net"]),
                test("net_host", &["net"]),
                test("wired", &["wire"]),
                test("extra_test", &["extra"]),
                test("std_test", &["std"]),
                { "name": "tool", "kind": ["bin"], "required-features": ["net"] },
                { "name": "plain", "kind": ["test"] }
            ]),
        )
    }

    fn workspace(packages: Vec<Value>, default_members: Option<&[&str]>) -> Workspace {
        let mut metadata = json!({ "packages": packages });
        if let Some(names) = default_members {
            metadata["workspace_default_members"] = json!(names
                .iter()
                .map(|n| format!("{n} 0.1.0"))
                .collect::<Vec<_>>());
        }
        read(&metadata)
    }

    fn fixture() -> Workspace {
        let user = package(
            "user",
            json!({}),
            json!([dep("tele", &["extra"])]),
            json!([]),
        );
        workspace(vec![tele(), user], Some(&["tele", "user"]))
    }

    /// Whether `target` (a test name) is run by `steps` in `ws`.
    fn runs(ws: &Workspace, target: &str, steps: &[&[&str]]) -> bool {
        let steps: Vec<(String, Vec<String>)> = steps
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("step {i}"), args(s)))
            .collect();
        let finding = find(ws, &steps);
        !finding
            .unrun
            .iter()
            .any(|t| t.contains(&format!("--test {target} ")))
    }

    #[test]
    fn an_unrun_gated_test_fails_and_passes_once_a_step_names_it() {
        let ws = fixture();
        assert_eq!(ws.tests.len(), 5, "bins and ungated tests are not counted");
        let mut steps = vec![
            ("test".to_string(), args(&["test"])),
            (
                "test net".to_string(),
                args(&[
                    "test",
                    "-p",
                    "tele",
                    "--features",
                    "net",
                    "--test",
                    "net_adapters",
                ]),
            ),
        ];
        assert_eq!(
            find(&ws, &steps).unrun,
            [
                "tele --test net_host (needs net)",
                "tele --test wired (needs wire)"
            ]
        );
        steps.push((
            "test net all".to_string(),
            args(&["test", "-p", "tele", "--features", "net", "--tests"]),
        ));
        assert_eq!(find(&ws, &steps), Finding::default());
    }

    #[test]
    fn a_whole_workspace_run_counts_what_other_members_ask_for() {
        let ws = fixture();
        assert!(runs(&ws, "extra_test", &[&["test"]]));
        assert!(runs(&ws, "extra_test", &[&["test", "--workspace"]]));
        // A `-p` run does not build `user`, so does not unify with it.
        assert!(!runs(&ws, "extra_test", &[&["test", "-p", "tele"]]));
    }

    #[test]
    fn a_plain_run_tests_the_default_members_only() {
        let user = package(
            "user",
            json!({}),
            json!([dep("tele", &["extra"])]),
            json!([]),
        );
        let ws = workspace(vec![tele(), user.clone()], Some(&["user"]));
        assert!(!runs(&ws, "std_test", &[&["test"]]));
        assert!(runs(&ws, "std_test", &[&["test", "--workspace"]]));
        // With no default members in the metadata, a plain run counts for nothing.
        let ws = workspace(vec![tele(), user], None);
        let finding = find(&ws, &[("test".into(), args(&["test"]))]);
        assert!(
            finding.uncounted[0].contains("no default members"),
            "{finding:?}"
        );
        assert!(!runs(&ws, "std_test", &[&["test"]]));
    }

    #[test]
    fn steps_that_select_other_targets_or_packages_do_not_count() {
        let ws = fixture();
        for step in [
            &["clippy", "-p", "tele", "--features", "net", "--all-targets"][..],
            &["test", "-p", "user", "--features", "tele/net"],
            &["test", "-p", "tele", "--features", "net", "--lib"],
            &["test", "-p", "tele", "--features", "other/net", "--tests"],
            &[
                "test",
                "-p",
                "tele",
                "-p",
                "user",
                "--features",
                "net",
                "--tests",
            ],
        ] {
            assert!(!runs(&ws, "net_host", &[step]), "{step:?} ran net_host");
        }
        // Qualified, all features, and the closure over `net` turning on `wire`.
        for step in [
            &["test", "-p", "tele", "-p", "user", "--features", "tele/net"][..],
            &["test", "-p", "tele", "--all-features", "--test", "net_host"],
            &[
                "test",
                "-p",
                "tele",
                "--release",
                "--features",
                "net",
                "--tests",
            ],
        ] {
            assert!(runs(&ws, "net_host", &[step]), "{step:?}");
        }
        assert!(runs(
            &ws,
            "wired",
            &[&["test", "-p", "tele", "--features", "net", "--test", "wired"]]
        ));
    }

    #[test]
    fn a_step_with_an_argument_the_check_does_not_model_counts_for_nothing() {
        let ws = fixture();
        let net = ["test", "-p", "tele", "--features", "net", "--tests"];
        assert!(runs(&ws, "net_host", &[&net]));
        for (step, named) in [
            (
                &["test", "-p", "tele", "--features", "net", "--no-run"][..],
                "`--no-run`",
            ),
            (
                &[
                    "test",
                    "--workspace",
                    "--exclude",
                    "user",
                    "--features",
                    "net",
                ],
                "`--exclude`",
            ),
            (
                &[
                    "test",
                    "-p",
                    "tele",
                    "--features",
                    "net",
                    "--",
                    "--exact",
                    "x",
                ],
                "`--`",
            ),
            (
                &["test", "-p", "tele", "--features", "net", "--test=net_host"],
                "`--test=net_host`",
            ),
            (
                &["test", "--package=tele", "--features", "net"],
                "`--package=tele`",
            ),
            (&["test", "-ptele", "--features", "net"], "`-ptele`"),
            (
                &[
                    "test",
                    "--manifest-path",
                    "fuzz/Cargo.toml",
                    "-p",
                    "tele",
                    "--features",
                    "net",
                ],
                "`--manifest-path`",
            ),
            (
                &[
                    "test",
                    "-p",
                    "tele",
                    "--features",
                    "net",
                    "--target",
                    "wasm32-unknown-unknown",
                ],
                "`--target`",
            ),
            (
                &["test", "--workspace", "-p", "tele", "--features", "net"],
                "`--workspace` with `-p`",
            ),
        ] {
            let finding = find(&ws, &[("probe".into(), args(step))]);
            assert!(
                finding.unrun.iter().any(|t| t.contains("net_host")),
                "{step:?} ran net_host"
            );
            assert_eq!(finding.uncounted.len(), 1, "{step:?}: {finding:?}");
            assert!(
                finding.uncounted[0].contains(named),
                "{step:?}: {finding:?}"
            );
        }
    }

    #[test]
    fn platform_specific_and_build_dependencies_unify_only_as_cargo_does() {
        let only_with = |d: Value| {
            let user = package("user", json!({}), json!([d]), json!([]));
            let ws = workspace(vec![tele(), user], Some(&["tele", "user"]));
            runs(&ws, "extra_test", &[&["test"]])
        };
        assert!(only_with(dep("tele", &["extra"])));
        let wasm = with(
            dep("tele", &["extra"]),
            "target",
            json!(r#"cfg(target_arch = "wasm32")"#),
        );
        assert!(!only_with(wasm), "a wasm-only dependency unified natively");
        for cfg in NATIVE_CFGS {
            assert!(
                only_with(with(dep("tele", &["extra"]), "target", json!(cfg))),
                "{cfg}"
            );
        }
        let build = with(dep("tele", &["extra"]), "kind", json!("build"));
        assert!(
            !only_with(build),
            "a build-dependency unified into the test build"
        );
    }

    #[test]
    fn a_test_false_target_runs_only_by_name() {
        let mut t = tele();
        t["targets"][2]["test"] = json!(false);
        assert_eq!(t["targets"][2]["name"], "net_host");
        let ws = workspace(vec![t], Some(&["tele"]));
        let named = [
            "test",
            "-p",
            "tele",
            "--features",
            "net",
            "--test",
            "net_host",
        ];
        for step in [
            &["test", "-p", "tele", "--features", "net"][..],
            &["test", "-p", "tele", "--features", "net", "--tests"],
            &["test", "-p", "tele", "--features", "net", "--all-targets"],
        ] {
            assert!(!runs(&ws, "net_host", &[step]), "{step:?}");
        }
        assert!(runs(&ws, "net_host", &[&named]));
    }

    #[test]
    fn a_dev_dependency_counts_only_for_a_selected_package() {
        // `top` depends on `side`, whose dev-dependency asks `tele` for `extra`.
        let side = package(
            "side",
            json!({}),
            json!([with(dep("tele", &["extra"]), "kind", json!("dev"))]),
            json!([]),
        );
        let top = package("top", json!({}), json!([dep("side", &[])]), json!([]));
        let ws = workspace(vec![tele(), side, top], Some(&["tele"]));
        assert!(!runs(
            &ws,
            "extra_test",
            &[&["test", "-p", "tele", "-p", "top"]]
        ));
        assert!(runs(
            &ws,
            "extra_test",
            &[&["test", "-p", "tele", "-p", "side"]]
        ));
    }

    #[test]
    fn an_optional_dependency_is_turned_on_by_dep_strong_and_implicit_features_not_weak() {
        // `opt` has `tele` optionally, renamed `t`, asking for `extra`.
        let opt = package(
            "opt",
            json!({ "a": ["dep:t"], "b": ["t/net"], "c": ["t?/wire"], "t": ["dep:t"] }),
            json!([with(
                with(dep("tele", &["extra"]), "optional", json!(true)),
                "rename",
                json!("t")
            )]),
            json!([]),
        );
        let ws = workspace(vec![tele(), opt], Some(&["tele"]));
        let step = |f: &'static str| -> Vec<&'static str> {
            vec!["test", "-p", "tele", "-p", "opt", "--features", f]
        };
        assert!(!runs(
            &ws,
            "extra_test",
            &[&["test", "-p", "tele", "-p", "opt"]]
        ));
        assert!(runs(&ws, "extra_test", &[&step("opt/a")]));
        assert!(
            runs(&ws, "extra_test", &[&step("opt/t")]),
            "the implicit feature"
        );
        assert!(runs(&ws, "net_host", &[&step("opt/b")]));
        assert!(
            runs(&ws, "extra_test", &[&step("opt/b")]),
            "`t/net` turns `t` on"
        );
        assert!(
            !runs(&ws, "extra_test", &[&step("opt/c")]),
            "`t?/wire` turned `t` on"
        );
        assert!(!runs(&ws, "wired", &[&step("opt/c")]));
        // With `t` on, the weak feature applies.
        assert!(runs(
            &ws,
            "wired",
            &[&[
                "test",
                "-p",
                "tele",
                "-p",
                "opt",
                "--features",
                "opt/a,opt/c"
            ]]
        ));
    }

    #[test]
    fn no_default_features_and_a_dependency_without_defaults() {
        let user = package("user", json!({}), json!([dep("tele", &[])]), json!([]));
        let lean = package(
            "lean",
            json!({}),
            json!([with(
                dep("tele", &[]),
                "uses_default_features",
                json!(false)
            )]),
            json!([]),
        );
        let ws = workspace(vec![tele(), user, lean], Some(&["tele"]));
        assert!(runs(&ws, "std_test", &[&["test", "-p", "tele"]]));
        assert!(!runs(
            &ws,
            "std_test",
            &[&["test", "-p", "tele", "--no-default-features"]]
        ));
        // A dependent that asks for `default` turns it back on; one without defaults does not.
        assert!(runs(
            &ws,
            "std_test",
            &[&["test", "-p", "tele", "-p", "user", "--no-default-features"]]
        ));
        assert!(!runs(
            &ws,
            "std_test",
            &[&["test", "-p", "tele", "-p", "lean", "--no-default-features"]]
        ));
    }

    #[test]
    fn features_reach_a_fixed_point_over_two_hops() {
        // `a` asks `b` for `fb`; `b`'s `fb` asks `tele` for `net`.
        let b = package(
            "b",
            json!({ "fb": ["tele/net"] }),
            json!([with(
                dep("tele", &[]),
                "uses_default_features",
                json!(false)
            )]),
            json!([]),
        );
        let a = package("a", json!({}), json!([dep("b", &["fb"])]), json!([]));
        let ws = workspace(vec![tele(), b, a], Some(&["tele"]));
        assert!(!runs(
            &ws,
            "net_host",
            &[&["test", "-p", "tele", "-p", "b"]]
        ));
        assert!(runs(&ws, "net_host", &[&["test", "-p", "tele", "-p", "a"]]));
    }
}
