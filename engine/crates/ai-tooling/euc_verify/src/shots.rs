//! Screenshot goldens: a folder of PNGs a gate's command wrote, compared with image goldens.
//!
//! A gate with [`ShotGoldens`] runs a game that saves screenshots of its key moments into
//! `{shots}` (Sky Pool Drop: `--shots DIR`). Each PNG is one golden, keyed by the gate's test,
//! the file stem, this machine's platform and GPU class, and the gate's build configuration.
//! The runner compares them once the command passes; [`propose_shots`] turns the ones without a
//! matching golden into proposals for a person to approve.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::finding::{FindingDraft, FindingKind};
use crate::gate::{Gate, ShotGoldens};
use crate::golden::{gpu_class, Artefact, Comparator, Comparison, GoldenKey, GoldenStore};
use crate::golden::{Principal, GPU_CLASS_ENV};
use crate::image::Image;
use crate::{VerifyError, VerifySettings};

/// This machine's platform part of a golden key: `linux`, `windows`, `macos`.
pub fn platform() -> &'static str {
    std::env::consts::OS
}

/// This machine's GPU class: `EUC_VERIFY_GPU_CLASS` when set, else the adapter a game would
/// pick (`euc_rhi`'s best adapter; lavapipe on a machine with no GPU). `None` without one.
pub fn machine_gpu_class() -> Option<String> {
    if let Ok(class) = std::env::var(GPU_CLASS_ENV) {
        if !class.trim().is_empty() {
            return Some(gpu_class(class.trim()));
        }
    }
    let instance = euc_rhi::Instance::new(&euc_rhi::InstanceDesc::default()).ok()?;
    let best = instance.best_adapter()?;
    instance
        .adapters()
        .into_iter()
        .find(|adapter| adapter.id == best)
        .map(|adapter| gpu_class(&adapter.name))
}

/// The comparator for a gate's screenshots: the project's image thresholds, or the gate's
/// `image_mean_max` and `image_p99_max` when it sets them.
pub fn shot_comparator(settings: &VerifySettings, gate: &Gate) -> Comparator {
    let mut settings = *settings;
    if let Some(mean) = gate.thresholds.get("image_mean_max") {
        settings.image_mean_max = *mean;
    }
    if let Some(p99) = gate.thresholds.get("image_p99_max") {
        settings.image_p99_max = *p99;
    }
    Comparator::image(&settings, Vec::new())
}

/// The golden key of the screenshot `name`.
pub fn shot_key(shots: &ShotGoldens, name: &str, platform: &str, gpu: &str) -> GoldenKey {
    GoldenKey::new(&shots.test, name, platform, Some(gpu), &shots.config)
}

/// The PNGs in `dir` that `shots` compares, by name (file stem), sorted.
pub fn shot_files(shots: &ShotGoldens, dir: &Path) -> Result<Vec<(String, PathBuf)>, VerifyError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(VerifyError::io(dir, err)),
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("png"))
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_string();
            shots.compares(&name).then_some((name, path))
        })
        .collect();
    out.sort();
    Ok(out)
}

/// One screenshot against its golden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotResult {
    pub name: String,
    pub path: PathBuf,
    pub comparison: Comparison,
    /// Where the golden and the heatmap were written, for a failed compare.
    #[serde(default)]
    pub evidence: Vec<PathBuf>,
}

/// A folder of screenshots against their goldens.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShotsReport {
    pub test: String,
    pub platform: String,
    pub gpu_class: String,
    pub config: String,
    pub results: Vec<ShotResult>,
    /// Expected screenshots the command did not write.
    pub missing: Vec<String>,
}

impl ShotsReport {
    pub fn passed(&self) -> bool {
        self.missing.is_empty()
            && !self.results.is_empty()
            && self.results.iter().all(|r| r.comparison.passed)
    }

    /// Screenshots with no approved golden.
    pub fn without_golden(&self) -> Vec<&ShotResult> {
        self.results
            .iter()
            .filter(|r| r.comparison.golden.is_none())
            .collect()
    }

    /// Screenshots that differ from their golden.
    pub fn mismatched(&self) -> Vec<&ShotResult> {
        self.results
            .iter()
            .filter(|r| r.comparison.golden.is_some() && !r.comparison.passed)
            .collect()
    }

    /// One line for the gate result.
    pub fn summary(&self) -> String {
        if self.results.is_empty() && self.missing.is_empty() {
            return format!("{}: the command wrote no screenshots", self.test);
        }
        let matched = self.results.iter().filter(|r| r.comparison.passed).count();
        let mut parts = vec![format!(
            "{}: {matched} of {} screenshots match their goldens on {}, {}, {}",
            self.test,
            self.results.len(),
            self.platform,
            self.gpu_class,
            self.config
        )];
        let differ: Vec<&str> = self.mismatched().iter().map(|r| r.name.as_str()).collect();
        if !differ.is_empty() {
            parts.push(format!("differ: {}", differ.join(", ")));
        }
        let none: Vec<&str> = self
            .without_golden()
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        if !none.is_empty() {
            parts.push(format!("no golden: {}", none.join(", ")));
        }
        if !self.missing.is_empty() {
            parts.push(format!("not taken: {}", self.missing.join(", ")));
        }
        parts.join("; ")
    }

    /// The findings a failed compare files: one per screenshot that differs, one for every
    /// screenshot without a golden together, and one for expected screenshots not taken.
    /// `relative` turns a path into the form findings carry.
    pub fn findings(&self, gate: &Gate, relative: &dyn Fn(&Path) -> String) -> Vec<FindingDraft> {
        let where_ = format!("{}, {}, {}", self.platform, self.gpu_class, self.config);
        let identity = |what: &str| {
            vec![
                self.test.clone(),
                what.to_string(),
                self.platform.clone(),
                self.gpu_class.clone(),
                self.config.clone(),
            ]
        };
        let mut drafts = Vec::new();
        for result in self.mismatched() {
            let mut draft = FindingDraft::new(
                FindingKind::GoldenMismatch,
                format!(
                    "{}/{} differs from its golden on {where_}: {}",
                    self.test, result.name, result.comparison.detail
                ),
                identity(&result.name),
            );
            draft.evidence = std::iter::once(&result.path)
                .chain(&result.evidence)
                .map(|path| relative(path))
                .collect();
            drafts.push(draft);
        }
        let none = self.without_golden();
        if !none.is_empty() {
            let names: Vec<&str> = none.iter().map(|r| r.name.as_str()).collect();
            let dir = none[0].path.parent().map(relative).unwrap_or_default();
            let mut draft = FindingDraft::new(
                FindingKind::GoldenMismatch,
                format!(
                    "{}: {} screenshots have no approved golden on {where_} ({}); propose them \
                     with `euc-verify golden propose-shots --gate {} --dir {dir} --task <task>` \
                     for a person to approve",
                    self.test,
                    none.len(),
                    names.join(", "),
                    gate.id
                ),
                identity("(no golden)"),
            );
            draft.evidence = none.iter().map(|r| relative(&r.path)).collect();
            drafts.push(draft);
        }
        if !self.missing.is_empty() {
            drafts.push(FindingDraft::new(
                FindingKind::ScenarioAssertion,
                format!(
                    "{}: the run did not take {}",
                    self.test,
                    self.missing.join(", ")
                ),
                identity("(not taken)"),
            ));
        }
        if self.results.is_empty() && self.missing.is_empty() {
            drafts.push(FindingDraft::new(
                FindingKind::GateFailure,
                self.summary(),
                identity("(no screenshots)"),
            ));
        }
        for draft in &mut drafts {
            draft.gate = Some(gate.id.clone());
            draft.suspected_crates = gate.scope.crates.clone();
        }
        drafts
    }
}

/// Compares the screenshots in `dir` with their goldens. With `evidence_dir`, writes the golden
/// and the heatmap of each failed compare into `<evidence_dir>/<name>/`.
pub fn compare_shots(
    store: &dyn GoldenStore,
    shots: &ShotGoldens,
    dir: &Path,
    gpu: &str,
    comparator: &Comparator,
    evidence_dir: Option<&Path>,
) -> Result<ShotsReport, VerifyError> {
    let files = shot_files(shots, dir)?;
    let mut results = Vec::new();
    for (name, path) in files {
        let actual = Artefact::Image(Image::load_png(&path)?);
        let key = shot_key(shots, &name, platform(), gpu);
        let comparison = store.compare(&key, &actual, comparator)?;
        let mut evidence = Vec::new();
        if let (Some(out), false) = (evidence_dir, comparison.passed) {
            let out = out.join(&name);
            for (file, image) in [
                ("golden.png", &comparison.golden_image),
                ("heatmap.png", &comparison.heatmap),
            ] {
                if let Some(image) = image {
                    let file = out.join(file);
                    image.save_png(&file)?;
                    evidence.push(file);
                }
            }
        }
        results.push(ShotResult {
            name,
            path,
            comparison,
            evidence,
        });
    }
    let missing = shots
        .expect
        .iter()
        .filter(|name| !results.iter().any(|r| &r.name == *name))
        .cloned()
        .collect();
    Ok(ShotsReport {
        test: shots.test.clone(),
        platform: platform().to_string(),
        gpu_class: gpu.to_string(),
        config: shots.config.clone(),
        results,
        missing,
    })
}

/// Proposes every screenshot of `report` that has no golden or differs from it, on `task`.
/// Returns `(name, proposal id)` for each.
pub fn propose_shots(
    store: &dyn GoldenStore,
    report: &ShotsReport,
    shots: &ShotGoldens,
    by: &Principal,
    task: &str,
) -> Result<Vec<(String, String)>, VerifyError> {
    let mut out = Vec::new();
    for result in report.results.iter().filter(|r| !r.comparison.passed) {
        let key = shot_key(shots, &result.name, &report.platform, &report.gpu_class);
        let image = Image::load_png(&result.path)?;
        let id = store.propose(&key, &Artefact::Image(image), by, task)?;
        out.push((result.name.clone(), id));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::parse_gates;
    use crate::golden::{FsGoldenStore, NoTasksDone, TaskBoard};

    struct Done;
    impl TaskBoard for Done {
        fn done_by(&self, _task: &str) -> Option<String> {
            Some("ollie".into())
        }
    }

    fn gate() -> Gate {
        let text = r#"[(id: "gate.golden.fixture", kind: Golden, scope: (crates: ["fixture_game"]),
            triggers: [Nightly], owner: "qa", timeout_s: 60,
            thresholds: {"image_mean_max": 0.02},
            run: Cargo(["run", "-p", "fixture_game", "--", "--shots", "{shots}"]),
            shots: Some((test: "fixture.tier1", config: "debug-8x8", only: ["r1-"],
                         expect: ["r1-a", "r1-z"])))]"#;
        parse_gates("verify/gates/t.ron", text).unwrap().remove(0)
    }

    fn image(shade: u8) -> Image {
        Image::new(8, 8, [shade, shade, shade, 255].repeat(64)).unwrap()
    }

    #[test]
    fn screenshots_compare_propose_and_match_once_a_person_approves() {
        let root = std::env::temp_dir().join(format!("euc_verify_shots_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("shots");
        fs::create_dir_all(&dir).unwrap();
        image(40).save_png(&dir.join("r1-a.png")).unwrap();
        image(200).save_png(&dir.join("r1-b.png")).unwrap();
        image(90).save_png(&dir.join("00-title.png")).unwrap();
        let gate = gate();
        let shots = gate.shots.clone().unwrap();
        let comparator = shot_comparator(&VerifySettings::default(), &gate);
        assert!(matches!(comparator, Comparator::ImageFlip { mean_max, .. } if mean_max == 0.02));

        let store = FsGoldenStore::at(&root.join("goldens"), &root.join("proposals"), NoTasksDone);
        let report = compare_shots(&store, &shots, &dir, "lavapipe", &comparator, None).unwrap();
        assert_eq!(report.results.len(), 2, "00-title is outside `only`");
        assert_eq!(report.missing, ["r1-z"]);
        assert!(!report.passed());
        assert_eq!(report.without_golden().len(), 2);
        let drafts = report.findings(&gate, &|p: &Path| p.display().to_string());
        assert_eq!(
            drafts.len(),
            2,
            "one for the goldens, one for the missing shot"
        );
        assert_eq!(drafts[0].kind, FindingKind::GoldenMismatch);
        assert!(drafts[0]
            .message
            .contains("propose-shots --gate gate.golden.fixture"));
        assert_eq!(drafts[1].kind, FindingKind::ScenarioAssertion);
        assert_eq!(drafts[0].suspected_crates, ["fixture_game"]);

        let agent = Principal::Agent("claude".into());
        let proposed = propose_shots(&store, &report, &shots, &agent, "T-7").unwrap();
        assert_eq!(proposed.len(), 2);
        assert!(
            store.approve(&proposed[0].1, &agent).is_err(),
            "agents never approve"
        );
        let approver = FsGoldenStore::at(&root.join("goldens"), &root.join("proposals"), Done);
        let person = Principal::Human("ollie".into());
        for (_, id) in &proposed {
            approver.approve(id, &person).unwrap();
        }

        let report = compare_shots(&store, &shots, &dir, "lavapipe", &comparator, None).unwrap();
        assert!(report.results.iter().all(|r| r.comparison.passed));
        // Another GPU class has no goldens.
        let other = compare_shots(&store, &shots, &dir, "radeon", &comparator, None).unwrap();
        assert_eq!(other.without_golden().len(), 2);

        // A darker r1-b differs; its golden and heatmap are written as evidence.
        image(120).save_png(&dir.join("r1-b.png")).unwrap();
        let evidence = root.join("compare");
        let report = compare_shots(
            &store,
            &shots,
            &dir,
            "lavapipe",
            &comparator,
            Some(&evidence),
        )
        .unwrap();
        let differ = report.mismatched();
        assert_eq!(differ.len(), 1);
        assert_eq!(differ[0].name, "r1-b");
        assert!(evidence.join("r1-b/heatmap.png").exists());
        assert!(
            report.summary().contains("differ: r1-b"),
            "{}",
            report.summary()
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_gate_with_shots_must_name_the_folder_and_the_reverse() {
        let without = r#"[(id: "g", kind: Golden, scope: (), triggers: [Nightly], owner: "qa",
            timeout_s: 1, run: Cargo(["run"]), shots: Some((test: "t", config: "c")))]"#;
        assert!(parse_gates("t.ron", without).is_err());
        let stray = r#"[(id: "g", kind: Golden, scope: (), triggers: [Nightly], owner: "qa",
            timeout_s: 1, run: Cargo(["run", "--shots", "{shots}"]))]"#;
        assert!(parse_gates("t.ron", stray).is_err());
        let bad_name = r#"[(id: "g", kind: Golden, scope: (), triggers: [Nightly], owner: "qa",
            timeout_s: 1, run: Cargo(["{shots}"]), shots: Some((test: "a b", config: "c")))]"#;
        assert!(parse_gates("t.ron", bad_name).is_err());
    }
}
