//! Goldens: approved artefacts that tests compare against, and the proposals that change them.
//!
//! An approved golden lives under [`GOLDENS_DIR`], a protected path: `objects/<hash>.<ext>`
//! holds the bytes and `index/<test>/<variant>+<platform>+<gpu>+<config>.json` the
//! [`GoldenEntry`] that names the approved hash. Code that renders or records never writes there.
//! It calls [`GoldenStore::propose`], which stores a [`Proposal`] under [`PROPOSALS_DIR`]
//! linked to a task, with the current golden and a heatmap beside it for the reviewer.
//! [`GoldenStore::approve`] is the only call that changes a golden, and it refuses an agent
//! caller and a task that no person has marked done (VER-D3). The task board stays the one
//! approval record; the store reads it through [`TaskBoard`].

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::finding::write_atomic;
use crate::image::{flip, FlipResult, Image, Rect, DEFAULT_PPD};
use crate::runner::unix_ms;
use crate::{VerifyError, VerifySettings};

/// Approved goldens, relative to the project root. A protected path.
pub const GOLDENS_DIR: &str = "goldens";
/// Golden proposals waiting for a person, relative to the project root.
pub const PROPOSALS_DIR: &str = "verify/golden-proposals";
/// The environment variable that names this machine's GPU class for image goldens, when the
/// adapter's own name should not be used (a runner class pinned by name).
pub const GPU_CLASS_ENV: &str = "EUC_VERIFY_GPU_CLASS";

/// Which golden: a test's artefact on one platform, GPU class and build configuration.
///
/// Every part is letters, digits, `.`, `_` and `-`, starting with a letter or digit, so a key
/// is also a safe file name. A `gpu_class` of `None` is for artefacts no GPU produced; an image
/// golden recorded on one GPU class never matches another.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenKey {
    pub test: String,
    pub variant: String,
    pub platform: String,
    pub gpu_class: Option<String>,
    pub build_config: String,
}

impl GoldenKey {
    pub fn new(
        test: impl Into<String>,
        variant: impl Into<String>,
        platform: impl Into<String>,
        gpu_class: Option<&str>,
        build_config: impl Into<String>,
    ) -> Self {
        Self {
            test: test.into(),
            variant: variant.into(),
            platform: platform.into(),
            gpu_class: gpu_class.map(str::to_string),
            build_config: build_config.into(),
        }
    }

    /// Checks every part is a safe name.
    pub fn validate(&self) -> Result<(), VerifyError> {
        let parts = [
            ("test", Some(&self.test)),
            ("variant", Some(&self.variant)),
            ("platform", Some(&self.platform)),
            ("gpu_class", self.gpu_class.as_ref()),
            ("build_config", Some(&self.build_config)),
        ];
        for (name, value) in parts {
            let Some(value) = value else { continue };
            if !safe_name(value) {
                return Err(VerifyError::Golden(format!(
                    "golden key {name} {value:?} must be letters, digits, '.', '_' or '-', \
                     starting with a letter or digit, at most 96 characters"
                )));
            }
        }
        Ok(())
    }

    /// The index file, relative to [`GOLDENS_DIR`].
    pub fn index_path(&self) -> String {
        format!(
            "index/{}/{}+{}+{}+{}.json",
            self.test,
            self.variant,
            self.platform,
            self.gpu_class.as_deref().unwrap_or("-"),
            self.build_config
        )
    }

    /// One line for logs: `test/variant on platform, gpu, config`.
    pub fn label(&self) -> String {
        format!(
            "{}/{} on {}, {}, {}",
            self.test,
            self.variant,
            self.platform,
            self.gpu_class.as_deref().unwrap_or("no GPU"),
            self.build_config
        )
    }
}

/// A GPU class for a [`GoldenKey`] from an adapter's name: lower case, runs of other characters
/// as one `-`. `"llvmpipe (LLVM 19.1.7, 256 bits)"` is `llvmpipe-llvm-19.1.7-256-bits`.
pub fn gpu_class(adapter_name: &str) -> String {
    let mut out = String::new();
    for c in adapter_name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '.' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches(['-', '.']).to_string();
    let out: String = out.chars().take(96).collect();
    if out.is_empty() || !out.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        "unknown-gpu".into()
    } else {
        out
    }
}

fn safe_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Who is calling: a person or an agent. Agents may propose goldens and never approve them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Principal {
    Human(String),
    Agent(String),
}

impl Principal {
    pub fn name(&self) -> &str {
        match self {
            Principal::Human(name) | Principal::Agent(name) => name,
        }
    }

    pub fn is_human(&self) -> bool {
        matches!(self, Principal::Human(_))
    }
}

/// The task board, as far as goldens need it. The studio and the engine tools implement it over
/// `euc_agents`' task store; this crate does not link the board.
pub trait TaskBoard: Send + Sync {
    /// The person who marked `task` done, or `None` while it is not done. Only people mark tasks
    /// done.
    fn done_by(&self, task: &str) -> Option<String>;
}

/// A board on which no task is done: proposals can be made, none approved.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTasksDone;

impl TaskBoard for NoTasksDone {
    fn done_by(&self, _task: &str) -> Option<String> {
        None
    }
}

/// What a golden holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Artefact {
    /// An image, stored as PNG and compared perceptually.
    Image(Image),
    /// Bytes compared exactly: a state hash, a schema, a schedule.
    Bytes(Vec<u8>),
}

/// How an artefact is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtefactFormat {
    Png,
    Bytes,
}

impl ArtefactFormat {
    fn extension(self) -> &'static str {
        match self {
            ArtefactFormat::Png => "png",
            ArtefactFormat::Bytes => "bin",
        }
    }
}

impl Artefact {
    pub fn format(&self) -> ArtefactFormat {
        match self {
            Artefact::Image(_) => ArtefactFormat::Png,
            Artefact::Bytes(_) => ArtefactFormat::Bytes,
        }
    }

    /// The content hash: of the size and pixels for an image (so PNG encoder settings do not
    /// matter), of the bytes otherwise.
    pub fn hash(&self) -> String {
        match self {
            Artefact::Image(image) => image.content_hash(),
            Artefact::Bytes(bytes) => blake3::hash(bytes).to_hex().to_string(),
        }
    }

    fn encode(&self) -> Result<Vec<u8>, VerifyError> {
        match self {
            Artefact::Image(image) => image.encode_png(),
            Artefact::Bytes(bytes) => Ok(bytes.clone()),
        }
    }

    fn read(path: &Path, format: ArtefactFormat) -> Result<Self, VerifyError> {
        match format {
            ArtefactFormat::Png => Image::load_png(path).map(Artefact::Image),
            ArtefactFormat::Bytes => fs::read(path)
                .map(Artefact::Bytes)
                .map_err(|err| VerifyError::io(path, err)),
        }
    }
}

/// An earlier approval of a key, newest last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub hash: String,
    pub proposal: String,
    pub task: String,
    pub approved_by: String,
    pub approved_at_ms: u64,
}

/// The approved golden for a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoldenEntry {
    pub key: GoldenKey,
    pub format: ArtefactFormat,
    pub hash: String,
    pub proposal: String,
    /// The task whose completion approved it.
    pub task: String,
    pub approved_by: String,
    pub approved_at_ms: u64,
    /// Approvals this one replaced, oldest first.
    #[serde(default)]
    pub history: Vec<Approval>,
}

/// Where a proposal stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Approved {
        by: String,
        at_ms: u64,
    },
    Rejected {
        by: String,
        reason: String,
        at_ms: u64,
    },
}

/// A proposed golden, waiting for its task to be done.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    pub key: GoldenKey,
    pub format: ArtefactFormat,
    pub hash: String,
    pub task: String,
    pub proposed_by: Principal,
    pub proposed_ms: u64,
    /// The approved hash it would replace, if there is one.
    pub replaces: Option<String>,
    /// How it differs from that golden, for the reviewer.
    pub comparison: Option<Comparison>,
    pub status: ProposalStatus,
}

impl Proposal {
    /// True while it waits for a person.
    pub fn is_pending(&self) -> bool {
        self.status == ProposalStatus::Pending
    }
}

/// A proposal as a reviewer sees it ([`FsGoldenStore::review`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ProposalReview {
    pub proposed: Artefact,
    /// The golden approved for the proposal's key now, when there is one.
    pub golden: Option<(GoldenEntry, Artefact)>,
    /// The proposed artefact against that golden, with the heatmap for images. `None` when the
    /// key has no golden yet.
    pub comparison: Option<Comparison>,
}

/// How to compare an artefact with its golden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Comparator {
    /// FLIP-like perceptual difference ([`crate::image::flip`]); pass when the mean and the
    /// 99th percentile are within limits. Masked rectangles are ignored.
    ImageFlip {
        mean_max: f32,
        p99_max: f32,
        #[serde(default)]
        masks: Vec<Rect>,
    },
    /// The content hashes match.
    Exact,
}

impl Comparator {
    /// An image comparator with the project's thresholds (`verify.golden.image_mean_max` and
    /// `verify.golden.image_p99_max`).
    pub fn image(settings: &VerifySettings, masks: Vec<Rect>) -> Self {
        Comparator::ImageFlip {
            mean_max: settings.image_mean_max as f32,
            p99_max: settings.image_p99_max as f32,
            masks,
        }
    }
}

/// The result of comparing an artefact with its golden.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub key: GoldenKey,
    pub passed: bool,
    /// The approved hash, or `None` when the key has no golden (which fails).
    pub golden: Option<String>,
    pub actual: String,
    pub mean: Option<f32>,
    pub p99: Option<f32>,
    pub max: Option<f32>,
    pub detail: String,
    /// The FLIP heatmap, when images were compared.
    #[serde(skip)]
    pub heatmap: Option<Image>,
    /// The golden image, when there is one.
    #[serde(skip)]
    pub golden_image: Option<Image>,
}

impl Comparison {
    /// Writes `golden.png`, `actual.png` and `heatmap.png` (those that exist) into `dir`, for a
    /// finding's evidence or a reviewer. Returns the paths written.
    pub fn save_images(&self, dir: &Path, actual: &Artefact) -> Result<Vec<PathBuf>, VerifyError> {
        let mut written = Vec::new();
        if let Artefact::Image(image) = actual {
            let path = dir.join("actual.png");
            image.save_png(&path)?;
            written.push(path);
        }
        for (name, image) in [
            ("golden.png", &self.golden_image),
            ("heatmap.png", &self.heatmap),
        ] {
            if let Some(image) = image {
                let path = dir.join(name);
                image.save_png(&path)?;
                written.push(path);
            }
        }
        Ok(written)
    }
}

/// Compares `actual` with `golden` (whose hash is `golden_hash`) by `comparator`.
pub fn compare_artefacts(
    key: &GoldenKey,
    golden: Option<(&str, &Artefact)>,
    actual: &Artefact,
    comparator: &Comparator,
) -> Comparison {
    let actual_hash = actual.hash();
    let mut comparison = Comparison {
        key: key.clone(),
        passed: false,
        golden: golden.map(|(hash, _)| hash.to_string()),
        actual: actual_hash.clone(),
        mean: None,
        p99: None,
        max: None,
        detail: String::new(),
        heatmap: None,
        golden_image: match golden {
            Some((_, Artefact::Image(image))) => Some(image.clone()),
            _ => None,
        },
    };
    let Some((golden_hash, golden)) = golden else {
        comparison.detail = format!(
            "no approved golden for {}: propose one on a task for a person to approve",
            key.label()
        );
        return comparison;
    };
    match (comparator, golden, actual) {
        (
            Comparator::ImageFlip {
                mean_max,
                p99_max,
                masks,
            },
            Artefact::Image(golden),
            Artefact::Image(actual),
        ) => match flip(golden, actual, DEFAULT_PPD, masks) {
            Ok(result) => {
                let FlipResult { mean, p99, max, .. } = result;
                comparison.mean = Some(mean);
                comparison.p99 = Some(p99);
                comparison.max = Some(max);
                comparison.passed = mean <= *mean_max && p99 <= *p99_max;
                comparison.detail = format!(
                    "FLIP mean {mean:.4} (limit {mean_max}), p99 {p99:.4} (limit {p99_max}), \
                     max {max:.4}"
                );
                comparison.heatmap = Some(result.heatmap());
            }
            Err(err) => comparison.detail = err.to_string(),
        },
        (Comparator::ImageFlip { .. }, _, _) => {
            comparison.detail = "an image comparator needs an image and an image golden".into();
        }
        (Comparator::Exact, _, _) => {
            comparison.passed = actual_hash == golden_hash;
            comparison.detail = if comparison.passed {
                "content hash matches".into()
            } else {
                format!("content hash {actual_hash} differs from the golden {golden_hash}")
            };
        }
    }
    comparison
}

/// Approved goldens and the proposals that change them.
pub trait GoldenStore: Send + Sync {
    /// The approved golden for `key`.
    fn get(&self, key: &GoldenKey) -> Result<Option<GoldenEntry>, VerifyError>;
    /// Stores `artefact` as a proposal for `key`, linked to `task`. Does not change the golden.
    /// Returns the proposal id.
    fn propose(
        &self,
        key: &GoldenKey,
        artefact: &Artefact,
        by: &Principal,
        task: &str,
    ) -> Result<String, VerifyError>;
    /// Makes a proposal the golden. Refused for an agent, with nothing written, and refused
    /// until a person has marked the proposal's task done.
    fn approve(&self, proposal: &str, by: &Principal) -> Result<GoldenEntry, VerifyError>;
    /// Compares `actual` with the approved golden for `key`.
    fn compare(
        &self,
        key: &GoldenKey,
        actual: &Artefact,
        comparator: &Comparator,
    ) -> Result<Comparison, VerifyError>;
}

/// A [`GoldenStore`] in the project's folders.
pub struct FsGoldenStore {
    goldens: PathBuf,
    proposals: PathBuf,
    board: Box<dyn TaskBoard>,
    settings: VerifySettings,
}

impl FsGoldenStore {
    /// The store under `project_root`, approving against `board`.
    pub fn new(project_root: &Path, board: impl TaskBoard + 'static) -> Self {
        Self::at(
            &project_root.join(GOLDENS_DIR),
            &project_root.join(PROPOSALS_DIR),
            board,
        )
    }

    /// A store with its folders somewhere else, for tests.
    pub fn at(goldens: &Path, proposals: &Path, board: impl TaskBoard + 'static) -> Self {
        Self {
            goldens: goldens.to_path_buf(),
            proposals: proposals.to_path_buf(),
            board: Box::new(board),
            settings: VerifySettings::default(),
        }
    }

    /// Thresholds for the comparison a proposal carries.
    pub fn with_settings(mut self, settings: VerifySettings) -> Self {
        self.settings = settings;
        self
    }

    pub fn goldens_dir(&self) -> &Path {
        &self.goldens
    }

    pub fn proposals_dir(&self) -> &Path {
        &self.proposals
    }

    fn object_path(&self, hash: &str, format: ArtefactFormat) -> PathBuf {
        self.goldens
            .join("objects")
            .join(format!("{hash}.{}", format.extension()))
    }

    fn entry_path(&self, key: &GoldenKey) -> PathBuf {
        self.goldens.join(key.index_path())
    }

    /// The folder of proposal `id`: `proposal.json`, `actual.*`, and for an image that replaces
    /// a golden, `golden.png` and `heatmap.png`.
    pub fn proposal_dir(&self, id: &str) -> Result<PathBuf, VerifyError> {
        if !valid_proposal_id(id) {
            return Err(VerifyError::Golden(format!("{id:?} is not a proposal id")));
        }
        Ok(self.proposals.join(id))
    }

    /// The approved artefact for `key` with its entry.
    pub fn load(&self, key: &GoldenKey) -> Result<Option<(GoldenEntry, Artefact)>, VerifyError> {
        let Some(entry) = self.get(key)? else {
            return Ok(None);
        };
        let artefact = Artefact::read(&self.object_path(&entry.hash, entry.format), entry.format)?;
        if artefact.hash() != entry.hash {
            return Err(VerifyError::Golden(format!(
                "the stored golden for {} does not match its hash {}",
                key.label(),
                entry.hash
            )));
        }
        Ok(Some((entry, artefact)))
    }

    pub fn proposal(&self, id: &str) -> Result<Option<Proposal>, VerifyError> {
        let path = self.proposal_dir(id)?.join("proposal.json");
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).map_err(|err| VerifyError::io(&path, err))?;
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|err| VerifyError::parse(&path, err))
    }

    /// The proposed artefact of proposal `id`.
    pub fn proposed(&self, proposal: &Proposal) -> Result<Artefact, VerifyError> {
        let path = self
            .proposal_dir(&proposal.id)?
            .join(format!("actual.{}", proposal.format.extension()));
        Artefact::read(&path, proposal.format)
    }

    /// Every approved golden, sorted by key. Index files that do not read are skipped.
    pub fn entries(&self) -> Result<Vec<GoldenEntry>, VerifyError> {
        let index = self.goldens.join("index");
        let tests = match fs::read_dir(&index) {
            Ok(tests) => tests,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(VerifyError::io(&index, err)),
        };
        let mut out = Vec::new();
        for test in tests.flatten().filter(|entry| entry.path().is_dir()) {
            for file in fs::read_dir(test.path()).into_iter().flatten().flatten() {
                let path = file.path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                let entry = fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<GoldenEntry>(&text).ok());
                if let Some(entry) = entry.filter(|entry| self.entry_path(&entry.key) == path) {
                    out.push(entry);
                }
            }
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }

    /// What a person looks at before approving `proposal`: the proposed artefact, the golden
    /// approved for its key now (which may have changed since it was proposed), and the two
    /// compared with the project's thresholds, with the FLIP heatmap for images.
    pub fn review(&self, proposal: &Proposal) -> Result<ProposalReview, VerifyError> {
        let proposed = self.proposed(proposal)?;
        let golden = self.load(&proposal.key)?;
        let comparison = golden.as_ref().map(|(entry, artefact)| {
            let comparator = match &proposed {
                Artefact::Image(_) => Comparator::image(&self.settings, Vec::new()),
                Artefact::Bytes(_) => Comparator::Exact,
            };
            compare_artefacts(
                &proposal.key,
                Some((&entry.hash, artefact)),
                &proposed,
                &comparator,
            )
        });
        Ok(ProposalReview {
            proposed,
            golden,
            comparison,
        })
    }

    /// Every proposal, oldest first. Unreadable folders are skipped.
    pub fn proposals(&self) -> Result<Vec<Proposal>, VerifyError> {
        let mut out = Vec::new();
        let entries = match fs::read_dir(&self.proposals) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(err) => return Err(VerifyError::io(&self.proposals, err)),
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if valid_proposal_id(&name)
                && let Ok(Some(proposal)) = self.proposal(&name)
            {
                out.push(proposal);
            }
        }
        out.sort_by(|a, b| (a.proposed_ms, &a.id).cmp(&(b.proposed_ms, &b.id)));
        Ok(out)
    }

    /// Closes a pending proposal without changing the golden. Agents may withdraw proposals.
    pub fn reject(&self, id: &str, by: &Principal, reason: &str) -> Result<(), VerifyError> {
        let mut proposal = self
            .proposal(id)?
            .ok_or_else(|| VerifyError::Golden(format!("no proposal {id}")))?;
        if proposal.status != ProposalStatus::Pending {
            return Err(VerifyError::Golden(format!("proposal {id} is not pending")));
        }
        proposal.status = ProposalStatus::Rejected {
            by: by.name().to_string(),
            reason: reason.to_string(),
            at_ms: unix_ms(),
        };
        self.write_proposal(&proposal)
    }

    fn write_proposal(&self, proposal: &Proposal) -> Result<(), VerifyError> {
        let path = self.proposal_dir(&proposal.id)?.join("proposal.json");
        let json = serde_json::to_string_pretty(proposal)
            .map_err(|err| VerifyError::Golden(err.to_string()))?;
        write_atomic(&path, json.as_bytes())
    }
}

/// Golden proposals as review links on their task (agent orchestration's AGENT-06): a
/// proposal names its task (`T-12`), and the task page lists it with its state. The link
/// approves nothing; a person still approves the proposal once the task is done.
impl euc_agents::LinkSource for FsGoldenStore {
    fn links(&self, task: u64) -> Result<Vec<euc_agents::TaskLink>, String> {
        use euc_agents::{LinkKind, LinkState, TaskLink};
        Ok(self
            .proposals()
            .map_err(|err| err.to_string())?
            .into_iter()
            .filter(|p| euc_agents::task_ref(&p.task) == Some(task))
            .map(|p| TaskLink {
                kind: LinkKind::GoldenProposal,
                summary: p.key.label(),
                state: match p.status {
                    ProposalStatus::Pending => LinkState::Pending,
                    ProposalStatus::Approved { by, .. } => LinkState::Approved { by },
                    ProposalStatus::Rejected { by, reason, .. } => {
                        LinkState::Rejected { by, reason }
                    }
                },
                id: p.id,
            })
            .collect())
    }
}

/// `GP-` and 16 hex digits.
fn valid_proposal_id(id: &str) -> bool {
    id.len() == 19
        && id.starts_with("GP-")
        && id[3..]
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

impl GoldenStore for FsGoldenStore {
    fn get(&self, key: &GoldenKey) -> Result<Option<GoldenEntry>, VerifyError> {
        key.validate()?;
        let path = self.entry_path(key);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).map_err(|err| VerifyError::io(&path, err))?;
        let entry: GoldenEntry =
            serde_json::from_str(&text).map_err(|err| VerifyError::parse(&path, err))?;
        if &entry.key != key {
            return Err(VerifyError::parse(
                &path,
                "its key does not match its file name",
            ));
        }
        Ok(Some(entry))
    }

    fn propose(
        &self,
        key: &GoldenKey,
        artefact: &Artefact,
        by: &Principal,
        task: &str,
    ) -> Result<String, VerifyError> {
        key.validate()?;
        if task.trim().is_empty() {
            return Err(VerifyError::Golden(
                "a golden proposal needs the task a person will review".into(),
            ));
        }
        let hash = artefact.hash();
        let current = self.load(key)?;
        if current
            .as_ref()
            .is_some_and(|(entry, _)| entry.hash == hash)
        {
            return Err(VerifyError::Golden(format!(
                "{} already is the golden for {}",
                hash,
                key.label()
            )));
        }
        let id = {
            let mut hasher = blake3::Hasher::new();
            hasher.update(key.index_path().as_bytes());
            hasher.update(hash.as_bytes());
            hasher.update(task.as_bytes());
            format!("GP-{}", &hasher.finalize().to_hex()[..16])
        };
        let dir = self.proposal_dir(&id)?;
        write_atomic(
            &dir.join(format!("actual.{}", artefact.format().extension())),
            &artefact.encode()?,
        )?;
        let comparison = match &current {
            Some((entry, golden)) => {
                let comparator = match artefact {
                    Artefact::Image(_) => Comparator::image(&self.settings, Vec::new()),
                    Artefact::Bytes(_) => Comparator::Exact,
                };
                let comparison =
                    compare_artefacts(key, Some((&entry.hash, golden)), artefact, &comparator);
                comparison.save_images(&dir, artefact)?;
                Some(comparison)
            }
            None => None,
        };
        let proposal = Proposal {
            id: id.clone(),
            key: key.clone(),
            format: artefact.format(),
            hash,
            task: task.to_string(),
            proposed_by: by.clone(),
            proposed_ms: unix_ms(),
            replaces: current.map(|(entry, _)| entry.hash),
            comparison,
            status: ProposalStatus::Pending,
        };
        self.write_proposal(&proposal)?;
        Ok(id)
    }

    fn approve(&self, proposal: &str, by: &Principal) -> Result<GoldenEntry, VerifyError> {
        // Checked before anything is read or written.
        let Principal::Human(person) = by else {
            return Err(VerifyError::AgentApproval(by.name().to_string()));
        };
        let mut proposal = self
            .proposal(proposal)?
            .ok_or_else(|| VerifyError::Golden(format!("no proposal {proposal}")))?;
        if proposal.status != ProposalStatus::Pending {
            return Err(VerifyError::Golden(format!(
                "proposal {} is not pending",
                proposal.id
            )));
        }
        let Some(done_by) = self.board.done_by(&proposal.task) else {
            return Err(VerifyError::Golden(format!(
                "task {} is not done: a person marks it done after reviewing proposal {}",
                proposal.task, proposal.id
            )));
        };
        let artefact = self.proposed(&proposal)?;
        if artefact.hash() != proposal.hash {
            return Err(VerifyError::Golden(format!(
                "proposal {} changed after it was proposed",
                proposal.id
            )));
        }
        let previous = self.get(&proposal.key)?;
        let object = self.object_path(&proposal.hash, proposal.format);
        if !object.exists() {
            write_atomic(&object, &artefact.encode()?)?;
        }
        let now = unix_ms();
        let mut history = Vec::new();
        if let Some(previous) = previous {
            history = previous.history;
            history.push(Approval {
                hash: previous.hash,
                proposal: previous.proposal,
                task: previous.task,
                approved_by: previous.approved_by,
                approved_at_ms: previous.approved_at_ms,
            });
        }
        let entry = GoldenEntry {
            key: proposal.key.clone(),
            format: proposal.format,
            hash: proposal.hash.clone(),
            proposal: proposal.id.clone(),
            task: proposal.task.clone(),
            approved_by: if done_by == *person {
                person.clone()
            } else {
                format!("{person} (task done by {done_by})")
            },
            approved_at_ms: now,
            history,
        };
        let json = serde_json::to_string_pretty(&entry)
            .map_err(|err| VerifyError::Golden(err.to_string()))?;
        write_atomic(&self.entry_path(&entry.key), json.as_bytes())?;
        proposal.status = ProposalStatus::Approved {
            by: person.clone(),
            at_ms: now,
        };
        self.write_proposal(&proposal)?;
        Ok(entry)
    }

    fn compare(
        &self,
        key: &GoldenKey,
        actual: &Artefact,
        comparator: &Comparator,
    ) -> Result<Comparison, VerifyError> {
        let golden = self.load(key)?;
        Ok(compare_artefacts(
            key,
            golden
                .as_ref()
                .map(|(entry, artefact)| (entry.hash.as_str(), artefact)),
            actual,
            comparator,
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Board(Mutex<BTreeMap<String, String>>);

    impl TaskBoard for std::sync::Arc<Board> {
        fn done_by(&self, task: &str) -> Option<String> {
            self.0.lock().ok()?.get(task).cloned()
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_verify_golden_{name}_{}", unix_ms()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn key() -> GoldenKey {
        GoldenKey::new("fixtures.box", "tier1", "linux", Some("lavapipe"), "debug")
    }

    /// Every file under `dir` with its bytes.
    fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        out
    }

    #[test]
    fn keys_must_be_safe_names() {
        assert!(key().validate().is_ok());
        assert_eq!(
            gpu_class("llvmpipe (LLVM 19.1.7, 256 bits)"),
            "llvmpipe-llvm-19.1.7-256-bits"
        );
        assert_eq!(gpu_class(" ()"), "unknown-gpu");
        assert!(GoldenKey::new(
            "t",
            "v",
            "p",
            Some(&gpu_class("NVIDIA GeForce RTX 4090")),
            "c"
        )
        .validate()
        .is_ok());
        assert_eq!(
            key().index_path(),
            "index/fixtures.box/tier1+linux+lavapipe+debug.json"
        );
        for bad in ["", "../x", ".hidden", "a/b", "a+b", "a b"] {
            let mut key = key();
            key.variant = bad.into();
            assert!(key.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn golden_proposal_links_to_task() {
        use euc_agents::{LinkKind, LinkSource, LinkState};
        let root = temp("links");
        let store = FsGoldenStore::at(&root.join("goldens"), &root.join("proposals"), NoTasksDone);
        let image = Artefact::Image(Image::filled(8, 8, [10, 20, 30, 255]));
        let agent = Principal::Agent("render-agent".into());
        let mine = store.propose(&key(), &image, &agent, "T-7").unwrap();
        let mut other_key = key();
        other_key.variant = "tier2".into();
        let gone = store.propose(&other_key, &image, &agent, "#7").unwrap();
        store.propose(&key(), &image, &agent, "T-8").unwrap();
        store.reject(&gone, &agent, "superseded").unwrap();
        let mut links = store.links(7).unwrap();
        links.sort();
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|l| l.kind == LinkKind::GoldenProposal));
        let of = |id: &str| links.iter().find(|l| l.id == id).unwrap();
        assert_eq!(of(&mine).state, LinkState::Pending);
        assert_eq!(of(&mine).summary, key().label());
        assert_eq!(
            of(&gone).state,
            LinkState::Rejected {
                by: "render-agent".into(),
                reason: "superseded".into()
            }
        );
        // Listing changes nothing: the proposal still waits for a person.
        assert!(store.proposal(&mine).unwrap().unwrap().is_pending());
        assert!(store.get(&key()).unwrap().is_none());
        assert!(store.links(9).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_approval_is_rejected_and_the_store_is_unchanged() {
        let root = temp("agent");
        let board = std::sync::Arc::new(Board::default());
        let store = FsGoldenStore::at(
            &root.join("goldens"),
            &root.join("proposals"),
            board.clone(),
        );
        let image = Artefact::Image(Image::filled(8, 8, [10, 20, 30, 255]));
        let id = store
            .propose(
                &key(),
                &image,
                &Principal::Agent("render-agent".into()),
                "T-1",
            )
            .unwrap();
        assert!(
            store.get(&key()).unwrap().is_none(),
            "proposing changes no golden"
        );
        board
            .0
            .lock()
            .unwrap()
            .insert("T-1".into(), "olivia".into());
        let before = snapshot(&root);
        let err = store
            .approve(&id, &Principal::Agent("render-agent".into()))
            .unwrap_err();
        assert!(matches!(err, VerifyError::AgentApproval(ref name) if name == "render-agent"));
        assert_eq!(snapshot(&root), before, "a refused approval writes nothing");
        assert!(store.get(&key()).unwrap().is_none());
        assert_eq!(
            store.proposal(&id).unwrap().unwrap().status,
            ProposalStatus::Pending
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_person_approves_once_the_task_is_done_and_history_is_kept() {
        let root = temp("human");
        let board = std::sync::Arc::new(Board::default());
        let store = FsGoldenStore::at(
            &root.join("goldens"),
            &root.join("proposals"),
            board.clone(),
        );
        let person = Principal::Human("olivia".into());
        let agent = Principal::Agent("render-agent".into());
        let first = Artefact::Image(Image::filled(16, 16, [10, 20, 30, 255]));
        let id = store.propose(&key(), &first, &agent, "T-1").unwrap();
        let err = store.approve(&id, &person).unwrap_err();
        assert!(err.to_string().contains("not done"), "{err}");
        board
            .0
            .lock()
            .unwrap()
            .insert("T-1".into(), "olivia".into());
        let entry = store.approve(&id, &person).unwrap();
        assert_eq!(entry.approved_by, "olivia");
        assert!(store.approve(&id, &person).is_err(), "approved once");

        let cmp = Comparator::image(&VerifySettings::default(), Vec::new());
        assert!(store.compare(&key(), &first, &cmp).unwrap().passed);
        let mut changed = Image::filled(16, 16, [10, 20, 30, 255]);
        for x in 0..16 {
            changed.set_pixel(x, 8, [250, 250, 250, 255]);
        }
        let changed = Artefact::Image(changed);
        let comparison = store.compare(&key(), &changed, &cmp).unwrap();
        assert!(!comparison.passed, "{}", comparison.detail);
        assert!(comparison.heatmap.is_some() && comparison.golden_image.is_some());

        let second = store.propose(&key(), &changed, &agent, "T-2").unwrap();
        let proposal = store.proposal(&second).unwrap().unwrap();
        assert!(proposal.is_pending());
        assert_eq!(proposal.replaces.as_deref(), Some(entry.hash.as_str()));
        let review = store.review(&proposal).unwrap();
        assert_eq!(review.proposed, changed);
        assert_eq!(review.golden.as_ref().unwrap().0.hash, entry.hash);
        let against = review.comparison.unwrap();
        assert!(!against.passed && against.heatmap.is_some());
        assert_eq!(store.entries().unwrap(), std::slice::from_ref(&entry));
        assert!(!proposal.comparison.unwrap().passed);
        let dir = store.proposal_dir(&second).unwrap();
        assert!(dir.join("heatmap.png").exists() && dir.join("golden.png").exists());
        board.0.lock().unwrap().insert("T-2".into(), "sam".into());
        let replaced = store.approve(&second, &person).unwrap();
        assert_eq!(replaced.approved_by, "olivia (task done by sam)");
        assert_eq!(replaced.history.len(), 1);
        assert_eq!(replaced.history[0].hash, entry.hash);
        assert!(store.compare(&key(), &changed, &cmp).unwrap().passed);
        assert!(store.propose(&key(), &changed, &agent, "T-3").is_err());
        assert_eq!(store.proposals().unwrap().len(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_golden_or_another_gpu_class_fails_and_bytes_compare_exactly() {
        let root = temp("missing");
        let store = FsGoldenStore::at(&root.join("goldens"), &root.join("proposals"), NoTasksDone);
        let image = Artefact::Image(Image::filled(4, 4, [0, 0, 0, 255]));
        let cmp = Comparator::image(&VerifySettings::default(), Vec::new());
        let comparison = store.compare(&key(), &image, &cmp).unwrap();
        assert!(!comparison.passed && comparison.golden.is_none());
        assert!(comparison.detail.contains("no approved golden"));
        assert!(store.entries().unwrap().is_empty());
        let id = store
            .propose(&key(), &image, &Principal::Agent("a".into()), "T-1")
            .unwrap();
        let review = store
            .review(&store.proposal(&id).unwrap().unwrap())
            .unwrap();
        assert!(review.golden.is_none() && review.comparison.is_none());
        assert_eq!(review.proposed, image);

        let bytes = Artefact::Bytes(b"state 42".to_vec());
        let golden = Artefact::Bytes(b"state 42".to_vec());
        let other = Artefact::Bytes(b"state 43".to_vec());
        let hash = golden.hash();
        assert!(
            compare_artefacts(&key(), Some((&hash, &golden)), &bytes, &Comparator::Exact).passed
        );
        assert!(
            !compare_artefacts(&key(), Some((&hash, &golden)), &other, &Comparator::Exact).passed
        );
        assert!(!compare_artefacts(&key(), Some((&hash, &golden)), &bytes, &cmp).passed);
        assert!(store.proposal("../../etc").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
