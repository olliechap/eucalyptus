//! VER-79: a `--full` run in parts, a crate each, for a machine that cannot run one command for as
//! long as all of it takes.
//!
//! `--full --part <dir>` runs the crates one after another and writes `<dir>/<crate>.json` when a
//! crate is through; run again, it does those that have no part yet. `--full --join <dir>` runs no
//! test: it takes the parts for the run's results and goes on as a run in one go does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{pairs, Args, Counts, Logged, Ran, TestId};

/// One crate's tests in a `--full` run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub package: String,
    /// The commit it ran at, with nothing changed on top.
    pub commit: String,
    pub native: bool,
    /// How long the crate's tests took together, two and more at a time.
    pub secs: f64,
    /// The tests that failed when the crate ran at this commit before, by `<target> <name>`.
    pub failed_before: BTreeSet<String>,
    pub tests: Vec<PartTest>,
}

/// What one test did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartTest {
    pub target: String,
    pub name: String,
    pub secs: f64,
    pub counted: bool,
    pub profiled: bool,
    /// The harness's line on the adapter, if it made a device.
    pub adapter: Option<String>,
    /// The end of its output, if it failed.
    pub failed: Option<String>,
    /// Label, signature and storage buffers a stage of each pipeline.
    pub pipelines: Vec<(String, String, Counts)>,
}

impl PartTest {
    pub(super) fn new(test: &TestId, ran: &Ran) -> PartTest {
        PartTest {
            target: test.target.clone(),
            name: test.name.clone(),
            secs: ran.time.as_secs_f64(),
            counted: ran.counted,
            profiled: ran.profiled,
            adapter: ran.adapter.clone(),
            failed: ran.failed.clone(),
            pipelines: pairs(&ran.logged)
                .into_iter()
                .map(|((label, signature), counts)| (label, signature, counts))
                .collect(),
        }
    }

    fn ran(self) -> Ran {
        let logged = |(label, signature, counts)| Logged {
            label,
            signature,
            counts,
            thread: "-".into(),
        };
        Ran {
            time: Duration::from_secs_f64(self.secs),
            logged: self.pipelines.into_iter().map(logged).collect(),
            counted: self.counted,
            profiled: self.profiled,
            adapter: self.adapter,
            failed: self.failed,
        }
    }
}

impl Part {
    /// How many of its tests failed.
    pub fn failures(&self) -> usize {
        self.tests.iter().filter(|t| t.failed.is_some()).count()
    }

    /// The tests that failed in this run or in one before it, by `<target> <name>`.
    pub fn failed_so_far(&self) -> BTreeSet<String> {
        let now = self.tests.iter().filter(|t| t.failed.is_some());
        let mut all = self.failed_before.clone();
        all.extend(now.map(|t| format!("{} {}", t.target, t.name)));
        all
    }

    fn path(dir: &Path, package: &str) -> PathBuf {
        dir.join(format!("{package}.json"))
    }

    /// Writes the part whole or not at all, so a run that is stopped leaves no half of one.
    pub fn write(&self, dir: &Path) -> Result<PathBuf, String> {
        let path = Self::path(dir, &self.package);
        let new = path.with_extension("json.new");
        let text = serde_json::to_string(self).map_err(|err| format!("{err}"))?;
        std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&new, text))
            .and_then(|()| std::fs::rename(&new, &path))
            .map_err(|err| format!("web-storage: {}: {err}", path.display()))?;
        Ok(path)
    }

    /// `package`'s part in `dir`, or `None` if there is none.
    pub fn read(dir: &Path, package: &str) -> Result<Option<Part>, String> {
        let path = Self::path(dir, package);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("web-storage: {}: {err}", path.display())),
        };
        let part: Part = serde_json::from_str(&text)
            .map_err(|err| format!("web-storage: {}: {err}", path.display()))?;
        if part.package != package {
            return Err(format!(
                "web-storage: {} is {}'s part",
                path.display(),
                part.package
            ));
        }
        Ok(Some(part))
    }
}

/// The results of `tests`, in their order, from the parts, and how long the parts took. Refuses
/// parts that are not all of one run in one go: of another commit or mode, on another adapter, with a
/// failed test, or not of just the tests listed now. A test that failed and then passed is a failure
/// too, unless `--filed` names it.
pub(super) fn join(
    parts: Vec<Part>,
    tests: &[TestId],
    targets: &BTreeSet<TestId>,
    commit: &str,
    args: &Args,
) -> Result<(Vec<Ran>, Duration), String> {
    let native = args.native;
    let mut problems = Vec::new();
    // Each adapter, and the first crate on it.
    let mut adapters: BTreeMap<String, String> = BTreeMap::new();
    let mut have: BTreeMap<TestId, PartTest> = BTreeMap::new();
    let mut secs = 0.0;
    for part in parts {
        let package = &part.package;
        if part.commit != commit {
            problems.push(format!(
                "{package}'s part ran at {}, not at {commit}",
                part.commit
            ));
        }
        if part.native != native {
            problems.push(format!("{package}'s part ran in the other mode (--native)"));
        }
        // In one go, one test with a device shows that there is an adapter for all.
        let counts = |t: &PartTest| t.counted && (native || t.profiled);
        if targets.iter().any(|t| t.package == *package) && !part.tests.iter().any(counts) {
            problems.push(format!(
                "no test of {package}'s part made a counting device, and some are targets"
            ));
        }
        for failed in &part.failed_before {
            let name = failed
                .split_once(' ')
                .map_or(failed.as_str(), |(_, name)| name);
            if !args.filed.iter().any(|filed| filed == name) {
                problems.push(format!(
                    "{package} {failed} failed before it passed at this commit: file it, and name \
                     it with --filed"
                ));
            }
        }
        for line in part.tests.iter().filter_map(|t| t.adapter.as_ref()) {
            // The driver's name is in quotes; what follows is the device's own limits.
            let name = line.split('"').nth(1).unwrap_or(line);
            if !adapters.contains_key(name) {
                adapters.insert(name.to_string(), package.clone());
            }
        }
        secs += part.secs;
        for test in part.tests {
            let id = TestId {
                package: package.clone(),
                target: test.target.clone(),
                name: test.name.clone(),
            };
            if test.failed.is_some() {
                problems.push(format!("{} failed", id.invocation()));
            }
            if have.insert(id.clone(), test).is_some() {
                problems.push(format!("{} is in the parts twice", id.invocation()));
            }
        }
    }
    if adapters.len() > 1 {
        problems.push(format!("the parts ran on different adapters: {adapters:?}"));
    }
    let mut results = Vec::with_capacity(tests.len());
    for test in tests {
        match have.remove(test) {
            Some(found) => results.push(found.ran()),
            None => problems.push(format!("{} is in no part", test.invocation())),
        }
    }
    for test in have.keys() {
        problems.push(format!(
            "{} is in a part and no test now",
            test.invocation()
        ));
    }
    if problems.is_empty() {
        return Ok((results, Duration::from_secs_f64(secs)));
    }
    let more = problems.len().saturating_sub(20);
    problems.truncate(20);
    if more > 0 {
        problems.push(format!("and {more} more"));
    }
    Err(format!(
        "web-storage: the parts do not make a full run:\n  {}",
        problems.join("\n  ")
    ))
}

#[cfg(test)]
mod tests {
    use super::super::{update_full, write_targets, Header, Targets, TestRun};
    use super::*;

    fn id(package: &str, name: &str) -> TestId {
        TestId {
            package: package.into(),
            target: "test:gpu".into(),
            name: name.into(),
        }
    }

    /// A test's run: how long, and the pipelines in the order it made them.
    fn ran(secs: f64, made: &[(&str, &str, Counts)]) -> Ran {
        Ran {
            time: Duration::from_secs_f64(secs),
            logged: made
                .iter()
                .map(|(label, signature, counts)| Logged {
                    label: label.to_string(),
                    signature: signature.to_string(),
                    counts: *counts,
                    thread: "t".into(),
                })
                .collect(),
            counted: true,
            profiled: true,
            adapter: Some("GPU tests run on adapter \"one\"".into()),
            failed: None,
        }
    }

    fn a_run() -> Vec<(TestId, Ran)> {
        let cull = ("a.cull", "11", [0, 0, 5]);
        vec![
            (
                id("a", "one"),
                ran(1.25, &[cull, ("a.draw", "12", [2, 1, 0])]),
            ),
            // Twice, with more buffers the second time.
            (
                id("a", "two"),
                ran(0.1, &[cull, ("a.cull", "11", [0, 0, 7])]),
            ),
            (id("a", "none"), ran(0.0, &[])),
            (id("b", "far"), ran(3.7, &[("b.draw", "21", [3, 3, 0])])),
        ]
    }

    fn parts_of(run: &[(TestId, Ran)]) -> Vec<Part> {
        let mut parts: BTreeMap<String, Part> = BTreeMap::new();
        for (test, ran) in run {
            let part = parts.entry(test.package.clone()).or_insert_with(|| Part {
                package: test.package.clone(),
                commit: "c0".into(),
                secs: 2.0,
                ..Part::default()
            });
            part.tests.push(PartTest::new(test, ran));
        }
        parts.into_values().collect()
    }

    fn tests_of(run: &[(TestId, Ran)]) -> Vec<TestId> {
        run.iter().map(|(test, _)| test.clone()).collect()
    }

    /// The targets file and the pairs a run ends in.
    fn ends_in(run: &[(TestId, Ran)]) -> (String, BTreeMap<super::super::Pair, Counts>) {
        let targets = Targets {
            tests: vec![id("a", "two"), id("b", "gone")],
            ..Targets::default()
        };
        let runs: Vec<TestRun> = run
            .iter()
            .map(|(test, ran)| TestRun {
                test: test.clone(),
                time: ran.time,
                pairs: pairs(&ran.logged).into_keys().collect(),
            })
            .collect();
        let entries = update_full(&targets, &runs).entries;
        let text = write_targets(
            &entries,
            &runs,
            &targets,
            &BTreeSet::new(),
            &Header::default(),
        );
        (text, pairs(run.iter().flat_map(|(_, ran)| &ran.logged)))
    }

    #[test]
    fn parts_joined_end_as_one_run_does() {
        let dir = std::env::temp_dir().join(format!("euc_ws_parts_{}", std::process::id()));
        let run = a_run();
        let tests = tests_of(&run);
        for part in parts_of(&run) {
            part.write(&dir).unwrap();
        }
        let parts: Vec<Part> = ["b", "a"]
            .iter()
            .map(|package| Part::read(&dir, package).unwrap().unwrap())
            .collect();
        assert_eq!(Part::read(&dir, "c").unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
        let targets = BTreeSet::from([id("a", "two")]);
        let (results, took) = join(parts, &tests, &targets, "c0", &Args::default()).unwrap();
        assert_eq!(took, Duration::from_secs(4));
        let joined: Vec<(TestId, Ran)> = tests.into_iter().zip(results).collect();
        assert_eq!(ends_in(&joined), ends_in(&run));
        assert_eq!(ends_in(&run).1.len(), 3);
    }

    #[test]
    fn what_is_not_one_run_is_refused() {
        let run = a_run();
        let tests = tests_of(&run);
        let targets = BTreeSet::from([id("a", "two")]);
        let refused = |parts: Vec<Part>, tests: &[TestId], why: &str| {
            let err = join(parts, tests, &targets, "c0", &Args::default()).unwrap_err();
            assert!(err.contains(why), "{err}");
        };
        let changed = |change: &dyn Fn(&mut Part)| {
            let mut parts = parts_of(&run);
            change(&mut parts[0]);
            parts
        };
        refused(changed(&|p| p.commit = "c1".into()), &tests, "ran at c1");
        refused(changed(&|p| p.native = true), &tests, "the other mode");
        refused(
            changed(&|p| p.tests[1].failed = Some("no".into())),
            &tests,
            "-- two --exact failed",
        );
        // A test left out, a whole crate left out, and one that is no longer there.
        refused(
            changed(&|p| p.tests.truncate(2)),
            &tests,
            "-- none --exact is in no part",
        );
        refused(parts_of(&run[..3]), &tests, "-- far --exact is in no part");
        refused(
            parts_of(&run),
            &tests[1..],
            "-- one --exact is in a part and no test now",
        );
        refused(
            changed(&|p| p.tests.push(p.tests[0].clone())),
            &tests,
            "in the parts twice",
        );
        refused(
            changed(&|p| p.tests[0].adapter = Some("GPU tests run on adapter \"two\"".into())),
            &tests,
            "different adapters",
        );
        // Failed, then passed on a second try.
        let again = || {
            changed(&|p| {
                let mut first = p.clone();
                first.tests[1].failed = Some("no".into());
                p.failed_before = first.failed_so_far();
            })
        };
        refused(again(), &tests, "test:gpu two failed before it passed");
        let filed = Args {
            filed: vec!["two".into()],
            ..Args::default()
        };
        assert!(join(again(), &tests, &targets, "c0", &filed).is_ok());
        // Without an adapter, or without the profile, a crate's tests pass and count nothing.
        refused(
            changed(&|p| p.tests.iter_mut().for_each(|t| t.counted = false)),
            &tests,
            "made a counting device",
        );
        refused(
            changed(&|p| p.tests.iter_mut().for_each(|t| t.profiled = false)),
            &tests,
            "made a counting device",
        );
    }
}
