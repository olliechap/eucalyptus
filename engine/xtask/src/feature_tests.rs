//! `xtask check-feature-tests` (BUILD-37): every `[[test]]` target with `required-features` is
//! run by some step of `ci/pre-merge.ron`. Cargo skips such a target, silently, in a run that
//! does not turn its features on, so a feature-gated test (TELE-23's `net_host`) could be
//! compiled by a clippy step and never run. Bins and examples are allowed: they are built, not
//! run.
//!
//! The targets come from `cargo metadata`, so a new one is covered with nothing to register. A
//! `Cargo(["test", ...])` step runs a target when it selects the target's package (`-p`, or the
//! whole workspace without one), selects the target (no target flag, `--tests`,
//! `--all-targets` or `--test <name>`) and turns on every required feature. A step's features
//! are the package's defaults (unless `--no-default-features`), its `--features` (bare, or
//! `package/feature`), or all with `--all-features`, then unified as cargo's resolver does: each
//! member the step builds turns on what its dependencies (dev-dependencies too, for a package
//! whose tests run) and its feature lists (`dep:x`, `x/f`, `x?/f`) ask of other members, to a
//! fixed point. Xtask steps are not read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

/// A feature-gated test target: package, target name, required features.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatedTest {
    pub package: String,
    pub name: String,
    pub required: Vec<String>,
}

/// One workspace member, as the check needs it.
#[derive(Clone, Debug, Default)]
pub struct Member {
    pub name: String,
    /// Each feature and what it turns on.
    pub features: Vec<(String, Vec<String>)>,
    /// Its dependencies on other workspace members.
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

/// The workspace's members and feature-gated test targets from a `cargo metadata` document.
pub fn read(metadata: &Value) -> (Vec<Member>, Vec<GatedTest>) {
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
                });
            }
        }
    }
    tests.sort_by(|a, b| (&a.package, &a.name).cmp(&(&b.package, &b.name)));
    (members, tests)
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
    /// `-p` packages; empty is the whole workspace.
    packages: Vec<String>,
    features: Vec<String>,
    all_features: bool,
    no_default: bool,
    /// `None`: every test target. `Some(names)`: only those `--test` targets.
    targets: Option<Vec<String>>,
}

impl TestStep {
    /// The step's selection, or `None` for a cargo step that is not `test` or runs no test
    /// target (`--lib`, `--doc`, `--bins` alone).
    fn parse(args: &[String]) -> Option<Self> {
        if args.first().map(String::as_str) != Some("test") {
            return None;
        }
        let mut step = TestStep::default();
        let mut named = Vec::new();
        let mut all_tests = false;
        let mut other_target = false;
        let mut args = args[1..].iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--" => break,
                "-p" | "--package" => step.packages.extend(args.next().cloned()),
                "--workspace" | "--all" => {}
                "--features" | "-F" => {
                    if let Some(list) = args.next() {
                        step.features.extend(
                            list.split([',', ' '])
                                .filter(|f| !f.is_empty())
                                .map(str::to_string),
                        );
                    }
                }
                "--all-features" => step.all_features = true,
                "--no-default-features" => step.no_default = true,
                "--test" => named.extend(args.next().cloned()),
                "--tests" | "--all-targets" => all_tests = true,
                "--lib" | "--bins" | "--examples" | "--benches" | "--doc" => other_target = true,
                "--bin" | "--example" | "--bench" | "--exclude" | "--target-dir" | "--profile"
                | "--target" | "-j" | "--jobs" | "--manifest-path" => {
                    other_target |= matches!(arg.as_str(), "--bin" | "--example" | "--bench");
                    args.next();
                }
                _ => {}
            }
        }
        step.targets = if all_tests || (named.is_empty() && !other_target) {
            None
        } else if named.is_empty() {
            return None;
        } else {
            Some(named)
        };
        Some(step)
    }

    /// The features this step turns on in each member it builds, as cargo's resolver unifies
    /// them: the selected packages' own, then what each built member's dependencies and feature
    /// lists ask of the members it depends on, to a fixed point.
    fn resolve(&self, members: &[Member]) -> BTreeMap<String, BTreeSet<String>> {
        let selected: Vec<&Member> = members
            .iter()
            .filter(|m| self.packages.is_empty() || self.packages.contains(&m.name))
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
            let mut asks: Vec<(String, String)> = Vec::new();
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
                    let enabled = !dep.optional
                        || closed.contains(&dep.key)
                        || entries.iter().any(|e| {
                            **e == format!("dep:{}", dep.key)
                                || e.strip_prefix(&format!("{}/", dep.key)).is_some()
                        });
                    if !enabled {
                        continue;
                    }
                    asks.push((dep.package.clone(), String::new()));
                    if dep.default {
                        asks.push((dep.package.clone(), "default".into()));
                    }
                    for f in &dep.features {
                        asks.push((dep.package.clone(), f.clone()));
                    }
                    for e in &entries {
                        let f = e
                            .strip_prefix(&format!("{}/", dep.key))
                            .or_else(|| e.strip_prefix(&format!("{}?/", dep.key)));
                        if let Some(f) = f {
                            asks.push((dep.package.clone(), f.to_string()));
                        }
                    }
                }
                let closed_now = closed;
                on.insert(member.name.clone(), closed_now);
            }
            let mut changed = false;
            for (package, feature) in asks {
                let set = on.entry(package).or_insert_with(|| {
                    changed = true;
                    BTreeSet::new()
                });
                if !feature.is_empty() && set.insert(feature) {
                    changed = true;
                }
            }
            if !changed {
                return on;
            }
        }
    }

    fn runs(&self, test: &GatedTest, on: &BTreeMap<String, BTreeSet<String>>) -> bool {
        if !self.packages.is_empty() && !self.packages.contains(&test.package) {
            return false;
        }
        if let Some(names) = &self.targets
            && !names.contains(&test.name)
        {
            return false;
        }
        on.get(&test.package)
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

/// The feature-gated test targets no step runs, each as `package --test name (features)`.
pub fn unrun(members: &[Member], tests: &[GatedTest], steps: &[Vec<String>]) -> Vec<String> {
    let steps: Vec<(TestStep, BTreeMap<String, BTreeSet<String>>)> = steps
        .iter()
        .filter_map(|s| TestStep::parse(s))
        .map(|step| {
            let on = step.resolve(members);
            (step, on)
        })
        .collect();
    tests
        .iter()
        .filter(|test| !steps.iter().any(|(step, on)| step.runs(test, on)))
        .map(|test| {
            format!(
                "{} --test {} (needs {})",
                test.package,
                test.name,
                test.required.join(", ")
            )
        })
        .collect()
}

/// The check over the workspace at `root` and its pre-merge pipeline.
pub fn check(root: &Path) -> Result<String, String> {
    use euc_build::{CiPipeline, CiStep, PRE_MERGE};
    let pipeline = CiPipeline::load(root, PRE_MERGE)?;
    let steps: Vec<Vec<String>> = pipeline
        .steps
        .iter()
        .filter_map(|step| match &step.step {
            CiStep::Cargo(args) => Some(args.clone()),
            _ => None,
        })
        .collect();
    let (members, tests) = read(&crate::server::local_metadata(root)?);
    let missing = unrun(&members, &tests, &steps);
    if missing.is_empty() {
        Ok(format!(
            "feature-gated tests check ok: {} test targets with required features, each run by a step of {PRE_MERGE}",
            tests.len()
        ))
    } else {
        Err(format!(
            "{} feature-gated test targets are run by no step of {PRE_MERGE}; add a step that runs each with its features (BUILD-37):\n  {}",
            missing.len(),
            missing.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// A fixture workspace: `tele` with a default and a `net` feature (which turns on `wire`),
    /// two `net` tests and a `wire` test; `user` depends on `tele` with `extra`.
    fn fixture() -> Value {
        serde_json::json!({
            "packages": [
                {
                    "name": "tele",
                    "features": { "default": ["std"], "std": [], "net": ["wire", "dep:ureq"], "wire": [], "extra": [] },
                    "dependencies": [],
                    "targets": [
                        { "name": "tele", "kind": ["lib"] },
                        { "name": "net_adapters", "kind": ["test"], "required-features": ["net"] },
                        { "name": "net_host", "kind": ["test"], "required-features": ["net"] },
                        { "name": "wired", "kind": ["test"], "required-features": ["wire"] },
                        { "name": "extra_test", "kind": ["test"], "required-features": ["extra"] },
                        { "name": "tool", "kind": ["bin"], "required-features": ["net"] },
                        { "name": "plain", "kind": ["test"] }
                    ]
                },
                {
                    "name": "user",
                    "features": {},
                    "dependencies": [ { "name": "tele", "features": ["extra"], "uses_default_features": true } ],
                    "targets": [ { "name": "user", "kind": ["lib"] } ]
                }
            ]
        })
    }

    #[test]
    fn an_unrun_gated_test_fails_and_passes_once_a_step_names_it() {
        let (members, tests) = read(&fixture());
        assert_eq!(tests.len(), 4, "bins and ungated tests are not counted");
        let mut steps = vec![
            args(&["test"]),
            args(&[
                "test",
                "-p",
                "tele",
                "--features",
                "net",
                "--test",
                "net_adapters",
            ]),
        ];
        assert_eq!(
            unrun(&members, &tests, &steps),
            [
                "tele --test net_host (needs net)",
                "tele --test wired (needs wire)"
            ]
        );
        steps.push(args(&[
            "test",
            "-p",
            "tele",
            "--features",
            "net",
            "--tests",
        ]));
        assert!(unrun(&members, &tests, &steps).is_empty());
    }

    #[test]
    fn a_whole_workspace_run_counts_what_other_members_ask_for() {
        let (members, tests) = read(&fixture());
        let only = |steps: &[Vec<String>]| unrun(&members, &tests, steps);
        // `user` asks for `extra`, so the plain workspace run runs `extra_test`.
        assert!(!only(&[args(&["test"])])
            .iter()
            .any(|t| t.contains("extra_test")));
        // A `-p` run does not unify with `user`.
        assert!(only(&[args(&["test", "-p", "tele"])])
            .iter()
            .any(|t| t.contains("extra_test")));
    }

    #[test]
    fn steps_that_select_other_targets_or_packages_do_not_count() {
        let (members, tests) = read(&fixture());
        for step in [
            args(&["clippy", "-p", "tele", "--features", "net", "--all-targets"]),
            args(&["test", "-p", "user", "--features", "tele/net"]),
            args(&["test", "-p", "tele", "--features", "net", "--lib"]),
            args(&["test", "-p", "tele", "--features", "other/net", "--tests"]),
        ] {
            let left = unrun(&members, &tests, std::slice::from_ref(&step));
            assert!(
                left.iter().any(|t| t.contains("net_host")),
                "{step:?} ran net_host"
            );
        }
        // Qualified, all features, and the closure over `net` turning on `wire`.
        for step in [
            args(&["test", "-p", "tele", "-p", "user", "--features", "tele/net"]),
            args(&["test", "-p", "tele", "--all-features", "--test", "net_host"]),
        ] {
            let left = unrun(&members, &tests, std::slice::from_ref(&step));
            assert!(
                !left.iter().any(|t| t.contains("net_host")),
                "{step:?}: {left:?}"
            );
        }
        let left = unrun(
            &members,
            &tests,
            &[args(&[
                "test",
                "-p",
                "tele",
                "--features",
                "net",
                "--test",
                "wired",
            ])],
        );
        assert!(!left.iter().any(|t| t.contains("wired")), "{left:?}");
    }
}
