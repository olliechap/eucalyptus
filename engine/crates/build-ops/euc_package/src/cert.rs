//! The release checklist report (PKG-07): whether one built package is ready to release.
//!
//! A [`Checklist`] is a RON file of rows. An `Auto` row names a verification gate and passes by
//! that gate's result alone, read as data from `euc-verify`'s `report.json`; a `Manual` row needs
//! a person's [`SignOff`] for the exact build. [`CertReport::evaluate`] joins the two and is pure:
//! no files, no clock. A gate that is unknown, was skipped or did not run never passes and can
//! never be waived.
//!
//! The engine's own checklists are in `cert/` ([`CERT_DIR`]) and hold its own ids and words. A
//! platform holder's requirement ids, text or paraphrases stay outside the repository: a row may
//! give one in [`CertItem::clause`] only in a file outside the project, and a report that used an
//! outside file is confidential and is not written inside the project.
//!
//! A person writes every sign-off and waiver. Nothing here writes one.
//!
//! Ruling: `reviews/pkg07-ruling.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::archive::verify_archive;
use crate::digest::hex_encode;
use crate::manifest::check_rel_path;
use crate::server_image::{ServerImage, DESCRIPTOR_FILE, DESCRIPTOR_FORMAT};
use crate::sign::refuse_inside;
use crate::verify::files_under;
use crate::web::{
    hashed_name, CONTENT_DIGESTS_META, CONTENT_META, CONTENT_VARIANTS_META, MODULE_FILE, PAGE_FILE,
    WASM_FILE,
};
use crate::{verify_install, Digest, PackageError, PlatformTarget, PublicKey, VerifyPolicy};

/// The folder of the engine's own checklists, relative to the project.
pub const CERT_DIR: &str = "cert";
/// The `schema` field of every report this version writes.
pub const CERT_REPORT_SCHEMA: &str = "euc_package.cert_report.v1";
/// The report's file names in `--out`.
pub const CERT_REPORT_JSON: &str = "cert-report.json";
pub const CERT_REPORT_MARKDOWN: &str = "cert-report.md";

/// The gate reports this reads: `euc_verify::report::REPORT_SCHEMA`.
const GATE_REPORT_SCHEMA: &str = "euc_verify.gate_report.v1";
const GATES_DIR: &str = "verify/gates";
const PEOPLE_FILE: &str = "agents/people.ron";

const TITLE: &str = "Engine release checklist. Not a platform holder's certification.";
const CONFIDENTIAL: &str = "Confidential: this report used a checklist kept outside the project.";
const COMMIT_NOTE: &str =
    "The package's engine commit is stated by the caller, not proven (PKG-35).";
const EVIDENCE_NOTE: &str = "The gate reports are unsigned.";

/// What a checklist is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[non_exhaustive]
pub enum CertPlatform {
    Pc,
    DedicatedServer,
    Web,
}

impl CertPlatform {
    /// The name on the command line, in reports and of the file in [`CERT_DIR`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pc => "pc",
            Self::DedicatedServer => "dedicated-server",
            Self::Web => "web",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Pc, Self::DedicatedServer, Self::Web]
            .into_iter()
            .find(|platform| platform.as_str() == text)
    }
}

/// How a row is judged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum CertKind {
    /// By the verification gate of this exact id.
    Auto { gate: String },
    /// By a person's sign-off.
    Manual,
}

/// One row of a checklist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertItem {
    pub id: String,
    /// One sentence: what must be true.
    pub text: String,
    pub kind: CertKind,
    /// A role from `agents/people.ron`, or a person's name.
    pub owner: String,
    /// What the gate checks for this row. Required on an `Auto` row.
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default = "yes")]
    pub waivable: bool,
    /// A platform holder's id for the requirement. Only in a file outside the project.
    #[serde(default)]
    pub clause: Option<String>,
}

fn yes() -> bool {
    true
}

/// The rows a release for one platform must meet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checklist {
    pub platform: CertPlatform,
    pub items: Vec<CertItem>,
}

/// RON with `evidence: "..."` for an `Option`.
fn from_ron<T: serde::de::DeserializeOwned>(what: &str, text: &str) -> Result<T, PackageError> {
    ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
        .from_str(text)
        .map_err(|err| PackageError::format(what, err))
}

fn read_text(path: &Path) -> Result<String, PackageError> {
    std::fs::read_to_string(path).map_err(|err| PackageError::io(path, err))
}

/// `Ok` when `problems` is empty, else one error with a line for each.
fn no_problems(problems: Vec<String>) -> Result<(), PackageError> {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(PackageError::Invalid(problems.join("\n")))
    }
}

impl Checklist {
    pub fn parse(text: &str) -> Result<Self, PackageError> {
        from_ron("checklist", text)
    }

    /// Refuses [`CertItem::clause`] in a file inside `project`. The bool: the file is outside it.
    pub fn load(path: &Path, project: &Path) -> Result<(Self, bool), PackageError> {
        let list: Self = from_ron(&path.display().to_string(), &read_text(path)?)?;
        let outside = refuse_inside(path, Some(project)).is_ok();
        if !outside {
            no_problems(
                list.items
                    .iter()
                    .filter(|item| item.clause.is_some())
                    .map(|item| {
                        format!(
                            "{}: row {} sets `clause`, and the file is inside the project: a \
                             platform holder's ids stay outside it",
                            path.display(),
                            item.id
                        )
                    })
                    .collect(),
            )?;
        }
        Ok((list, outside))
    }

    /// Checks the rows against the gate registry's ids. The error has every problem, a line
    /// each.
    pub fn check(&self, gates: &BTreeSet<String>) -> Result<(), PackageError> {
        no_problems(self.problems(gates))
    }

    fn problems(&self, gates: &BTreeSet<String>) -> Vec<String> {
        let mut problems = Vec::new();
        let platform = self.platform.as_str();
        if self.items.is_empty() {
            problems.push(format!("the {platform} checklist has no rows"));
        }
        let mut seen = BTreeSet::new();
        for item in &self.items {
            let id = &item.id;
            if id.trim().is_empty() {
                problems.push(format!("a row of the {platform} checklist has no id"));
            } else if !seen.insert(id.as_str()) {
                problems.push(format!("{id}: two rows have this id"));
            }
            if item.text.trim().is_empty() {
                problems.push(format!("{id}: it does not say what must be true"));
            }
            if item.owner.trim().is_empty() {
                problems.push(format!("{id}: it has no owner"));
            }
            if let CertKind::Auto { gate } = &item.kind {
                if !gates.contains(gate) {
                    problems.push(format!("{id}: no gate {gate:?} in {GATES_DIR}"));
                }
                if item.evidence.as_deref().unwrap_or("").trim().is_empty() {
                    problems.push(format!(
                        "{id}: an Auto row says in `evidence` what its gate checks for it"
                    ));
                }
            }
        }
        problems
    }
}

/// Every gate id in the project's `verify/gates/*.ron`.
pub fn gate_ids(project: &Path) -> Result<BTreeSet<String>, PackageError> {
    /// Verification owns the rest of a gate's fields.
    #[derive(Deserialize)]
    struct GateRow {
        id: String,
    }
    let mut ids = BTreeSet::new();
    for path in ron_files(&project.join(GATES_DIR))? {
        let rows: Vec<GateRow> = from_ron(&path.display().to_string(), &read_text(&path)?)?;
        ids.extend(rows.into_iter().map(|row| row.id));
    }
    Ok(ids)
}

/// The `.ron` files directly in `dir`, sorted.
pub fn ron_files(dir: &Path) -> Result<Vec<PathBuf>, PackageError> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| PackageError::io(dir, err))? {
        let path = entry.map_err(|err| PackageError::io(dir, err))?.path();
        if path.extension().is_some_and(|ext| ext == "ron") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Who holds each role, from the project's `agents/people.ron`; nobody without the file.
pub fn people(project: &Path) -> Result<BTreeMap<String, Vec<String>>, PackageError> {
    #[derive(Deserialize)]
    struct People {
        roles: BTreeMap<String, Vec<String>>,
    }
    let path = project.join(PEOPLE_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let people: People = from_ron(&path.display().to_string(), &read_text(&path)?)?;
    Ok(people.roles)
}

/// How a gate ended, from best to worst. Only a result that says the gate ran can be waived, so
/// `Skipped` is the worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Pass,
    Flaky,
    Fail,
    TimedOut,
    Skipped,
}

/// One `euc-verify` report's results.
#[derive(Clone, Debug)]
pub struct GateEvidence {
    /// The file's name.
    pub name: String,
    pub run_id: String,
    /// Of the file's bytes.
    pub blake3: Digest,
    commit: String,
    results: BTreeMap<String, (Outcome, String)>,
    /// Gate to follow-up task.
    quarantined: BTreeMap<String, String>,
}

impl GateEvidence {
    /// Reads a gate report. It counts only when it is of `commit`, from a clean tree and over
    /// the whole workspace; the error says which of these failed.
    pub fn read(name: &str, json: &[u8], commit: &str) -> Result<Self, PackageError> {
        #[derive(Deserialize)]
        struct Head {
            schema: String,
        }
        #[derive(Deserialize)]
        struct Report {
            run_id: String,
            suite: Suite,
            build: Build,
            results: Vec<Row>,
            #[serde(default)]
            quarantined: Vec<Quarantined>,
        }
        #[derive(Deserialize)]
        struct Suite {
            whole_workspace: bool,
        }
        #[derive(Deserialize)]
        struct Build {
            commit: String,
            dirty: bool,
        }
        #[derive(Deserialize)]
        struct Row {
            gate: String,
            outcome: Outcome,
            detail: String,
        }
        #[derive(Deserialize)]
        struct Quarantined {
            gate: String,
            task: String,
        }

        let commit = check_commit(commit)?;
        let format = |err| PackageError::format(name, err);
        let head: Head = serde_json::from_slice(json).map_err(format)?;
        if head.schema != GATE_REPORT_SCHEMA {
            return Err(PackageError::format(
                name,
                format!("its schema is {:?}, not {GATE_REPORT_SCHEMA}", head.schema),
            ));
        }
        let report: Report = serde_json::from_slice(json).map_err(format)?;
        let mut problems = Vec::new();
        if report.build.commit != commit {
            problems.push(format!(
                "{name} is of commit {:?}, not {commit}",
                report.build.commit
            ));
        }
        if report.build.dirty {
            problems.push(format!("{name} ran on a tree with uncommitted changes"));
        }
        if !report.suite.whole_workspace {
            problems.push(format!("{name} covers only part of the workspace"));
        }
        no_problems(problems)?;

        let mut results = BTreeMap::new();
        for row in report.results {
            keep_worse(&mut results, row.gate, (row.outcome, row.detail));
        }
        Ok(Self {
            name: name.to_string(),
            run_id: report.run_id,
            blake3: Digest::of(json),
            commit,
            results,
            quarantined: report
                .quarantined
                .into_iter()
                .map(|q| (q.gate, q.task))
                .collect(),
        })
    }
}

/// Records `result` for `gate` unless a result as bad or worse is there.
fn keep_worse(
    results: &mut BTreeMap<String, (Outcome, String)>,
    gate: String,
    result: (Outcome, String),
) {
    match results.get(&gate) {
        Some((known, _)) if *known >= result.0 => {}
        _ => {
            results.insert(gate, result);
        }
    }
}

/// `commit` in lower case when it is a full commit id. An empty one never matches: `euc-verify`
/// writes an empty commit outside a repository.
fn check_commit(commit: &str) -> Result<String, PackageError> {
    if commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(commit.to_ascii_lowercase())
    } else {
        Err(PackageError::Invalid(format!(
            "the engine commit {commit:?} is not 40 hex digits"
        )))
    }
}

/// What a person decided about a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    /// A `Manual` row holds for this build.
    Done,
    /// The row does not hold, and the build may ship anyway for the reason in the note.
    Waived,
}

/// A person's decision about one row for one build. A person writes it, never a tool or an
/// agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignOff {
    pub item: String,
    /// The exact [`CertBuild::key`]. A decision never carries over to another build.
    pub build: String,
    pub by: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub decision: Decision,
    /// The reason, required to waive.
    #[serde(default)]
    pub note: String,
}

impl SignOff {
    /// Reads a sign-off file: a RON list.
    pub fn load(path: &Path) -> Result<Vec<Self>, PackageError> {
        from_ron(&path.display().to_string(), &read_text(path)?)
    }
}

/// The build a report is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CertBuild {
    pub platform: CertPlatform,
    /// Names the build in sign-offs: the package's build id, or for a web release 32 hex
    /// digits of a blake3 over every file it ships.
    pub key: String,
    /// The engine commit whose gates count, as the caller states it.
    pub engine_commit: String,
}

impl CertBuild {
    /// Checks `package` and reads its build key. `trusted` is for PC packages, which are signed;
    /// server images and web releases are not.
    pub fn open(
        platform: CertPlatform,
        package: &Path,
        trusted: &[PublicKey],
        commit: &str,
    ) -> Result<Self, PackageError> {
        let engine_commit = check_commit(commit)?;
        let key = match platform {
            CertPlatform::Pc => pc_key(package, trusted)?,
            CertPlatform::DedicatedServer => server_key(package)?,
            CertPlatform::Web => web_key(package)?,
        };
        Ok(Self {
            platform,
            key,
            engine_commit,
        })
    }
}

fn pc_key(package: &Path, trusted: &[PublicKey]) -> Result<String, PackageError> {
    let verified = if package.is_dir() {
        verify_install(package, trusted, VerifyPolicy::STRICT)?
    } else {
        verify_archive(package, trusted, VerifyPolicy::STRICT)?
    };
    let manifest = verified.manifest;
    if !matches!(manifest.target, PlatformTarget::Pc { .. }) {
        return Err(PackageError::Invalid(format!(
            "the package is for {}, not a PC",
            manifest.target.tag()
        )));
    }
    if !manifest.shipping {
        return Err(PackageError::Invalid(
            "the package is not a shipping one; pack it with --shipping".into(),
        ));
    }
    Ok(manifest.build_id.to_hex())
}

/// Checks an OCI layout [`crate::server_image::build_server_image`] wrote: every blob against
/// its digest, and the engine's descriptor, which nothing signs, against the image's own labels.
fn server_key(package: &Path) -> Result<String, PackageError> {
    let read = |rel: &str| {
        let path = package.join(rel);
        std::fs::read(&path).map_err(|err| PackageError::io(&path, err))
    };
    let blob = |digest: &str| -> Result<Vec<u8>, PackageError> {
        let hex = digest
            .strip_prefix("sha256:")
            .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| {
                PackageError::format("server image", format!("{digest:?} is not a sha256 digest"))
            })?;
        let rel = format!("blobs/sha256/{hex}");
        let bytes = read(&rel)?;
        if hex_encode(&Sha256::digest(&bytes)) != hex {
            return Err(PackageError::FileMismatch(rel));
        }
        Ok(bytes)
    };
    let json = |what: &str, bytes: &[u8]| -> Result<serde_json::Value, PackageError> {
        serde_json::from_slice(bytes).map_err(|err| PackageError::format(what, err))
    };

    let image: ServerImage = serde_json::from_slice(&read(DESCRIPTOR_FILE)?)
        .map_err(|err| PackageError::format(DESCRIPTOR_FILE, err))?;
    if image.format != DESCRIPTOR_FORMAT {
        return Err(PackageError::format(
            DESCRIPTOR_FILE,
            format!("format {} is not {DESCRIPTOR_FORMAT}", image.format),
        ));
    }
    let manifest = blob(&image.oci_digest)?;
    if Digest::of(&manifest) != image.digest {
        return Err(PackageError::FileMismatch(format!(
            "{DESCRIPTOR_FILE}'s digest of the image manifest"
        )));
    }
    let index = json("index.json", &read("index.json")?)?;
    let listed: Vec<Option<&str>> = index["manifests"]
        .as_array()
        .map(|all| all.iter().map(|m| m["digest"].as_str()).collect())
        .unwrap_or_default();
    if listed != [Some(image.oci_digest.as_str())] {
        return Err(PackageError::FileMismatch("index.json".into()));
    }
    let manifest = json("the image manifest", &manifest)?;
    let named = |value: &serde_json::Value| value["digest"].as_str().unwrap_or("").to_string();
    for layer in manifest["layers"].as_array().into_iter().flatten() {
        blob(&named(layer))?;
    }
    let config = json("the image config", &blob(&named(&manifest["config"]))?)?;

    let mut problems = Vec::new();
    let proof = image.features_proof;
    for (wrong, why) in [
        (proof.editor, "its build has the editor feature on"),
        (proof.tools, "its build has the tools feature on"),
        (proof.test_only, "its build has a test-only feature on"),
        (
            image.accepted_unsigned,
            "it accepts an unsigned client build",
        ),
        (
            image.accepted_dev,
            "it accepts a client signed with a dev key",
        ),
        (image.needs_base, "it is not assembled onto its base image"),
    ] {
        if wrong {
            problems.push(format!("the server image cannot ship: {why}"));
        }
    }
    let labels = &config["config"]["Labels"];
    for (label, value) in [
        ("build-id", image.build_id.to_hex()),
        ("accepted-manifests", image.accepted_manifests.join(",")),
        ("accepted-dev", image.accepted_dev.to_string()),
        ("accepted-unsigned", image.accepted_unsigned.to_string()),
        ("editor", proof.editor.to_string()),
        ("tools", proof.tools.to_string()),
        ("test-only", proof.test_only.to_string()),
    ] {
        if labels[format!("org.eucalyptus.{label}")].as_str() != Some(value.as_str()) {
            problems.push(format!(
                "{DESCRIPTOR_FILE} and the image's {label} label differ"
            ));
        }
    }
    no_problems(problems)?;
    Ok(image.build_id.to_hex())
}

/// Checks a release folder [`crate::web::pack_web`] wrote. The page names the module
/// and the packages by hash, and the module names the wasm so; each is checked here, and so is that
/// each `.br` and `.gz` copy, which a host serves in a file's place, holds that file. The key is a
/// hash of every other file's path and content, the notices and wasm-bindgen's snippets included.
fn web_key(package: &Path) -> Result<String, PackageError> {
    let path = package.join(PAGE_FILE);
    let page_bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
    let page =
        std::str::from_utf8(&page_bytes).map_err(|err| PackageError::format(PAGE_FILE, err))?;
    let page = without_comments(page);
    let files = files_under(package)?;

    let module = hashed_file(package, &files, MODULE_FILE, &page, '"', "./")?;
    let module = String::from_utf8_lossy(&module);
    hashed_file(package, &files, WASM_FILE, &module, '\'', "")?;

    let mut tags = 0;
    let mut meta = |name: &str| -> Result<Option<String>, PackageError> {
        let open = format!("<meta name=\"{name}\" content=\"");
        let mut found = page
            .match_indices(&open)
            .filter_map(|(at, _)| page[at + open.len()..].split('"').next());
        let content = found.next().map(str::to_string);
        if found.next().is_some() {
            return Err(PackageError::format(
                PAGE_FILE,
                format!("it has two {name} metas"),
            ));
        }
        tags += usize::from(content.is_some());
        Ok(content)
    };
    let content = meta(CONTENT_META)?;
    let variants = meta(CONTENT_VARIANTS_META)?;
    let digests = meta(CONTENT_DIGESTS_META)?;
    // The browser reads any spelling of the tag; this reads the one `pack_web` writes.
    if page.matches(CONTENT_META).count() != tags {
        return Err(PackageError::format(
            PAGE_FILE,
            format!("it names {CONTENT_META} in a form a web release does not write"),
        ));
    }

    let first_word = |text: &str| text.split_whitespace().next().map(str::to_string);
    let mut named: BTreeSet<String> = content.iter().filter_map(|text| first_word(text)).collect();
    named.extend(
        variants
            .iter()
            .flat_map(|text| text.split(';').filter_map(first_word)),
    );
    // A page that names no package makes the client load `content.mpak`, so every package in the
    // folder has to be pinned too.
    named.extend(files.iter().filter(|f| f.ends_with(".mpak")).cloned());

    let mut pins: BTreeMap<&str, &str> = BTreeMap::new();
    for entry in digests.as_deref().unwrap_or("").split(';') {
        match entry.split_whitespace().collect::<Vec<_>>()[..] {
            [] => {}
            [url, digest] if pins.insert(url, digest).is_none() => {}
            _ => {
                return Err(PackageError::format(
                    PAGE_FILE,
                    format!("its {CONTENT_DIGESTS_META} meta does not read"),
                ))
            }
        }
    }
    if let Some(url) = named.iter().find(|url| !pins.contains_key(url.as_str())) {
        return Err(PackageError::Invalid(format!(
            "{PAGE_FILE} does not pin the content package {url}"
        )));
    }
    for (url, pin) in pins {
        check_rel_path(url)?;
        let reader = euc_io::PackageReader::open(&package.join(url), euc_io::VerifyMode::Never)
            .map_err(|err| PackageError::format(url, err))?;
        let digest = reader
            .digest()
            .map_err(|err| PackageError::format(url, err))?;
        let whole = reader
            .verify_all()
            .map_err(|err| PackageError::format(url, err))?
            .ok();
        if digest.to_string() != pin || !whole {
            return Err(PackageError::FileMismatch(format!(
                "{url}, as {PAGE_FILE} pins it"
            )));
        }
    }
    for copy in &files {
        check_copy(package, copy)?;
    }
    let originals: BTreeSet<&String> = files.iter().filter(|f| !is_copy(f)).collect();
    let mut key = blake3::Hasher::new();
    for file in originals {
        let path = package.join(file);
        let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
        // The length keeps a path and what follows it apart.
        key.update(&(file.len() as u64).to_le_bytes());
        key.update(file.as_bytes());
        key.update(blake3::hash(&bytes).as_bytes());
    }
    Ok(key.finalize().to_hex()[..32].to_string())
}

/// True for the compressed copy of another file.
fn is_copy(file: &str) -> bool {
    matches!(file.rsplit_once('.'), Some((_, "br" | "gz")))
}

/// A `.br` or `.gz` file must unpack to the file it is named after; any other file passes.
fn check_copy(package: &Path, copy: &str) -> Result<(), PackageError> {
    let Some((name, ext @ ("br" | "gz"))) = copy.rsplit_once('.') else {
        return Ok(());
    };
    let read = |rel: &str| {
        let path = package.join(rel);
        std::fs::read(&path).map_err(|err| PackageError::io(&path, err))
    };
    let (packed, original) = (read(copy)?, read(name)?);
    if crate::web::unpack(&packed, ext == "br", original.len()).as_ref() == Some(&original) {
        Ok(())
    } else {
        Err(PackageError::FileMismatch(copy.to_string()))
    }
}

/// `page` without its HTML comments.
fn without_comments(page: &str) -> String {
    let mut out = String::new();
    let mut rest = page;
    while let Some((before, comment)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = comment.split_once("-->").map_or("", |(_, after)| after);
    }
    out + rest
}

/// The bytes of the content-hashed form of `base` that `text` names between `quote`s after
/// `prefix`, checked against the hash in its name.
fn hashed_file(
    package: &Path,
    files: &[String],
    base: &str,
    text: &str,
    quote: char,
    prefix: &str,
) -> Result<Vec<u8>, PackageError> {
    let (stem, ext) = base.rsplit_once('.').unwrap_or((base, ""));
    let name = files
        .iter()
        .find(|file| {
            file.strip_prefix(&format!("{stem}."))
                .and_then(|rest| rest.strip_suffix(&format!(".{ext}")))
                .is_some_and(|hash| hash.len() == 16 && !hash.contains('/'))
                && text.contains(&format!("{quote}{prefix}{file}{quote}"))
        })
        .ok_or_else(|| {
            PackageError::MissingFile(format!(
                "the content-hashed {base} (pack the release with `euc-package package --target \
                 web`)"
            ))
        })?;
    let path = package.join(name);
    let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
    if hashed_name(base, &bytes) != *name {
        return Err(PackageError::FileMismatch(name.clone()));
    }
    Ok(bytes)
}

/// Where a row stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertStatus {
    /// Its gate passed.
    Pass,
    /// Its gate failed, was skipped or did not run.
    Fail,
    /// It waits for a person.
    ManualPending,
    /// A person signed it off for this build.
    SignedOff,
    /// A person waived it for this build.
    Waived,
}

impl CertStatus {
    /// True when the row still blocks the release.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Fail | Self::ManualPending)
    }

    fn words(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::ManualPending => "pending",
            Self::SignedOff => "signed off",
            Self::Waived => "waived",
        }
    }
}

/// A row and where it stands, with the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertItemStatus {
    pub item: CertItem,
    pub status: CertStatus,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertVerdict {
    /// Every row is `Pass`, `SignedOff` or `Waived`.
    Ready,
    Blocked,
}

/// A gate report the evaluation read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CertEvidence {
    pub file: String,
    pub run_id: String,
    pub blake3: Digest,
}

/// Whether one build is ready to release. It holds no time of its own: the same inputs give the
/// same bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertReport {
    pub schema: String,
    pub build: CertBuild,
    /// A checklist from outside the project was used.
    pub confidential: bool,
    pub evidence: Vec<CertEvidence>,
    /// Sorted by id.
    pub items: Vec<CertItemStatus>,
    pub verdict: CertVerdict,
}

impl CertReport {
    /// Judges `build` by `checklists`. Pure: no files, no clock. Refuses a checklist that does
    /// not check, is for another platform or repeats another's row, evidence of another commit,
    /// and a sign-off that breaks a rule; the error has every problem, a line each.
    pub fn evaluate(
        build: CertBuild,
        checklists: &[Checklist],
        confidential: bool,
        gates: &BTreeSet<String>,
        evidence: &[GateEvidence],
        signoffs: &[SignOff],
        people: &BTreeMap<String, Vec<String>>,
    ) -> Result<Self, PackageError> {
        let mut problems = Vec::new();
        let mut items: BTreeMap<&str, &CertItem> = BTreeMap::new();
        for list in checklists {
            if list.platform != build.platform {
                problems.push(format!(
                    "a checklist for {} does not apply to a {} build",
                    list.platform.as_str(),
                    build.platform.as_str()
                ));
            }
            problems.extend(list.problems(gates));
            let mut own = BTreeSet::new();
            for item in &list.items {
                // A repeat within the list is in `problems` already.
                if own.insert(item.id.as_str()) && items.insert(&item.id, item).is_some() {
                    problems.push(format!(
                        "{}: another checklist has this row; a checklist adds rows and never \
                         replaces one",
                        item.id
                    ));
                }
            }
        }
        if checklists.is_empty() {
            problems.push("there is no checklist".into());
        }
        for file in evidence {
            if file.commit != build.engine_commit {
                problems.push(format!(
                    "{} is of commit {}, not {}",
                    file.name, file.commit, build.engine_commit
                ));
            }
        }
        no_problems(problems)?;

        let mut results = BTreeMap::new();
        let mut quarantined: BTreeMap<&str, &str> = BTreeMap::new();
        for file in evidence {
            for (gate, (outcome, detail)) in &file.results {
                keep_worse(&mut results, gate.clone(), (*outcome, detail.clone()));
            }
            quarantined.extend(file.quarantined.iter().map(|(g, t)| (&**g, &**t)));
        }

        let mut decisions: BTreeMap<&str, &SignOff> = BTreeMap::new();
        let mut problems = Vec::new();
        for entry in signoffs {
            let id = &entry.item;
            if decisions.insert(id, entry).is_some() {
                problems.push(format!("{id}: two sign-offs name this row"));
            }
            match items.get(id.as_str()) {
                Some(item) => problems.extend(
                    sign_off_problems(entry, item, &build.key, people)
                        .into_iter()
                        .map(|why| format!("{id}: {why}")),
                ),
                None => problems.push(format!("{id}: a sign-off names a row no checklist has")),
            }
        }

        let mut rows = Vec::new();
        for (id, item) in items {
            let (standing, detail) = stand(item, &results, &quarantined);
            let Some(entry) = decisions.get(id) else {
                rows.push(CertItemStatus {
                    item: item.clone(),
                    status: standing.status(),
                    detail,
                });
                continue;
            };
            let (status, did) = match entry.decision {
                Decision::Done => (CertStatus::SignedOff, "signed off"),
                Decision::Waived => (CertStatus::Waived, "waived"),
            };
            if entry.decision == Decision::Waived {
                match standing {
                    Standing::Pending | Standing::RanAndFailed => {}
                    Standing::NoResult => problems.push(format!(
                        "{id}: {detail}; a result can be waived, the absence of one cannot"
                    )),
                    Standing::Passed => problems.push(format!(
                        "{id}: its gate passed, so there is nothing to waive"
                    )),
                }
            }
            let mut by = format!("{did} by {} on {}", entry.by.trim(), entry.date);
            if !entry.note.trim().is_empty() {
                let _ = write!(by, ": {}", entry.note.trim());
            }
            if standing == Standing::RanAndFailed {
                let _ = write!(by, " ({detail})");
            }
            rows.push(CertItemStatus {
                item: item.clone(),
                status,
                detail: by,
            });
        }
        no_problems(problems)?;

        let blocked = rows.iter().any(|row| row.status.is_open());
        Ok(Self {
            schema: CERT_REPORT_SCHEMA.into(),
            build,
            // A clause comes only from an outside file, whatever the caller says.
            confidential: confidential || rows.iter().any(|row| row.item.clause.is_some()),
            evidence: evidence
                .iter()
                .map(|file| CertEvidence {
                    file: file.name.clone(),
                    run_id: file.run_id.clone(),
                    blake3: file.blake3,
                })
                .collect(),
            items: rows,
            verdict: if blocked {
                CertVerdict::Blocked
            } else {
                CertVerdict::Ready
            },
        })
    }

    /// The rows that block the release.
    pub fn open_items(&self) -> usize {
        self.items.iter().filter(|row| row.status.is_open()).count()
    }

    /// [`PackageError::CertBlocked`] unless the verdict is `Ready`.
    pub fn require_ready(&self) -> Result<(), PackageError> {
        match self.verdict {
            CertVerdict::Ready => Ok(()),
            CertVerdict::Blocked => Err(PackageError::CertBlocked(
                u32::try_from(self.open_items()).unwrap_or(u32::MAX),
            )),
        }
    }

    fn count(&self, status: CertStatus) -> usize {
        self.items.iter().filter(|row| row.status == status).count()
    }

    fn verdict_word(&self) -> &'static str {
        match self.verdict {
            CertVerdict::Ready => "ready",
            CertVerdict::Blocked => "blocked",
        }
    }

    fn counts(&self) -> String {
        let mut out = format!(
            "{} fail, {} pending, {} waived, {} pass",
            self.count(CertStatus::Fail),
            self.count(CertStatus::ManualPending),
            self.count(CertStatus::Waived),
            self.count(CertStatus::Pass),
        );
        let signed = self.count(CertStatus::SignedOff);
        if signed > 0 {
            let _ = write!(out, ", {signed} signed off");
        }
        out
    }

    /// One line: the verdict, the counts and the build key.
    pub fn summary(&self) -> String {
        format!(
            "cert: {}: {} (build {})",
            self.verdict_word(),
            self.counts(),
            self.build.key
        )
    }

    fn notes(&self) -> Vec<&'static str> {
        let mut notes = vec![TITLE, COMMIT_NOTE, EVIDENCE_NOTE];
        if self.confidential {
            notes.insert(0, CONFIDENTIAL);
        }
        notes
    }

    /// The record: fields in a fixed order, rows sorted by id.
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Json<'a> {
            schema: &'a str,
            confidential: bool,
            notes: Vec<&'a str>,
            build: Build<'a>,
            verdict: CertVerdict,
            open: usize,
            waived: usize,
            evidence: &'a [CertEvidence],
            items: Vec<Row<'a>>,
        }
        #[derive(Serialize)]
        struct Build<'a> {
            platform: &'a str,
            key: &'a str,
            engine_commit: &'a str,
        }
        #[derive(Serialize)]
        struct Row<'a> {
            id: &'a str,
            status: CertStatus,
            detail: &'a str,
            owner: &'a str,
            /// Null on a manual row.
            gate: Option<&'a str>,
            text: &'a str,
            evidence: Option<&'a str>,
            waivable: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            clause: Option<&'a str>,
        }
        let json = Json {
            schema: &self.schema,
            confidential: self.confidential,
            notes: self.notes(),
            build: Build {
                platform: self.build.platform.as_str(),
                key: &self.build.key,
                engine_commit: &self.build.engine_commit,
            },
            verdict: self.verdict,
            open: self.open_items(),
            waived: self.count(CertStatus::Waived),
            evidence: &self.evidence,
            items: self
                .items
                .iter()
                .map(|row| Row {
                    id: &row.item.id,
                    status: row.status,
                    detail: &row.detail,
                    owner: &row.item.owner,
                    gate: match &row.item.kind {
                        CertKind::Auto { gate } => Some(gate),
                        CertKind::Manual => None,
                    },
                    text: &row.item.text,
                    evidence: row.item.evidence.as_deref(),
                    waivable: row.item.waivable,
                    clause: row.item.clause.as_deref(),
                })
                .collect(),
        };
        let mut text = serde_json::to_string_pretty(&json).unwrap_or_default();
        text.push('\n');
        text
    }

    /// For people: the header, the verdict, the open rows, then the rest.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        if self.confidential {
            let _ = writeln!(out, "**{CONFIDENTIAL}**\n");
        }
        let _ = writeln!(
            out,
            "# Release checklist: {}\n\n{TITLE}\n\n\
             - Verdict: **{}** ({})\n- Waivers: {}\n- Build: `{}`\n- Engine commit: `{}`. \
             {COMMIT_NOTE}",
            self.build.platform.as_str(),
            self.verdict_word(),
            self.counts(),
            self.count(CertStatus::Waived),
            self.build.key,
            self.build.engine_commit,
        );
        for file in &self.evidence {
            let _ = writeln!(
                out,
                "- Gate report: {}, run {}, blake3 `{}`",
                cell(&file.file),
                cell(&file.run_id),
                file.blake3
            );
        }
        let _ = writeln!(out, "- {EVIDENCE_NOTE}");
        for (title, open) in [("Open rows", true), ("Other rows", false)] {
            let rows: Vec<&CertItemStatus> = self
                .items
                .iter()
                .filter(|row| row.status.is_open() == open)
                .collect();
            let _ = writeln!(out, "\n## {title}\n");
            if rows.is_empty() {
                out.push_str("None.\n");
                continue;
            }
            out.push_str(
                "| Id | Status | Owner | What must be true | Detail |\n|---|---|---|---|---|\n",
            );
            for row in rows {
                let id = match &row.item.clause {
                    Some(clause) => format!("{} ({clause})", row.item.id),
                    None => row.item.id.clone(),
                };
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} |",
                    cell(&id),
                    row.status.words(),
                    cell(&row.item.owner),
                    cell(&row.item.text),
                    cell(&row.detail)
                );
            }
        }
        out
    }

    /// Writes both files into `out`, each through a temporary file and a rename. A confidential
    /// report is refused an `out` inside `project`.
    pub fn write(&self, out: &Path, project: &Path) -> Result<(), PackageError> {
        if self.confidential && refuse_inside(out, Some(project)).is_err() {
            return Err(PackageError::Invalid(format!(
                "{} is inside the project, and this report used a checklist kept outside it; \
                 write it outside too",
                out.display()
            )));
        }
        crate::write_atomic(&out.join(CERT_REPORT_JSON), self.to_json().as_bytes())?;
        crate::write_atomic(
            &out.join(CERT_REPORT_MARKDOWN),
            self.to_markdown().as_bytes(),
        )
    }
}

/// `text` on one line of a Markdown table.
fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "\\|")
        .replace('<', "&lt;")
}

/// Where a row stands before anyone's decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    Passed,
    RanAndFailed,
    /// Its gate was skipped or did not run.
    NoResult,
    /// A manual row.
    Pending,
}

impl Standing {
    fn status(self) -> CertStatus {
        match self {
            Self::Passed => CertStatus::Pass,
            Self::RanAndFailed | Self::NoResult => CertStatus::Fail,
            Self::Pending => CertStatus::ManualPending,
        }
    }
}

fn stand(
    item: &CertItem,
    results: &BTreeMap<String, (Outcome, String)>,
    quarantined: &BTreeMap<&str, &str>,
) -> (Standing, String) {
    let CertKind::Auto { gate } = &item.kind else {
        return (
            Standing::Pending,
            format!("waits for {} to sign it off", item.owner),
        );
    };
    let Some((outcome, why)) = results.get(gate) else {
        return (Standing::NoResult, format!("{gate} did not run"));
    };
    let (standing, mut detail) = match outcome {
        Outcome::Pass => (Standing::Passed, format!("{gate} passed")),
        Outcome::Flaky => (Standing::Passed, format!("{gate} passed on a retry")),
        Outcome::Fail => (Standing::RanAndFailed, format!("{gate} failed")),
        Outcome::TimedOut => (Standing::RanAndFailed, format!("{gate} timed out")),
        Outcome::Skipped => (Standing::NoResult, format!("{gate} was skipped")),
    };
    if standing != Standing::Passed && !why.trim().is_empty() {
        let _ = write!(detail, ": {}", why.trim());
    }
    if let Some(task) = quarantined.get(gate.as_str()) {
        let _ = write!(detail, "; under quarantine ({task})");
    }
    (standing, detail)
}

/// What is wrong with a sign-off for `item`, leaving out what its gate's result decides.
fn sign_off_problems(
    entry: &SignOff,
    item: &CertItem,
    key: &str,
    people: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let mut problems = Vec::new();
    if entry.build != key {
        problems.push(format!(
            "the sign-off is for build {:?}, not {key}; none carries over",
            entry.build
        ));
    }
    let by = entry.by.trim();
    if by.is_empty() {
        problems.push("the sign-off names nobody".into());
    }
    if !is_date(&entry.date) {
        problems.push(format!("{:?} is not a YYYY-MM-DD date", entry.date));
    }
    match entry.decision {
        Decision::Done if item.kind != CertKind::Manual => problems
            .push("an Auto row passes by its gate and nothing else, so nobody signs it off".into()),
        Decision::Done => {}
        Decision::Waived => {
            if entry.note.trim().is_empty() {
                problems.push("a waiver needs its reason in `note`".into());
            }
            if !item.waivable {
                problems.push("this row cannot be waived".into());
            }
        }
    }
    // Names compare as the studio compares them: case does not matter.
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let is = |name: &String| same(name, by);
    // Roles compare the same way, and two spellings of one role share their people.
    let holders: Vec<&String> = people
        .iter()
        .filter(|(role, _)| same(role, &item.owner))
        .flat_map(|(_, names)| names)
        .collect();
    let allowed = if !holders.is_empty() {
        holders.into_iter().any(is)
    } else if people.values().flatten().any(|n| same(n, &item.owner)) {
        // An owner who is one of the people, not a role.
        is(&item.owner)
    } else {
        true
    };
    if !allowed {
        problems.push(format!(
            "{by} may not sign for {}; {PEOPLE_FILE} says who holds that role",
            item.owner
        ));
    }
    problems
}

fn is_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |text: &str, len: usize| {
        (text.len() == len && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
    };
    match parts[..] {
        [year, month, day] => {
            number(year, 4).is_some()
                && number(month, 2).is_some_and(|m| (1..=12).contains(&m))
                && number(day, 2).is_some_and(|d| (1..=31).contains(&d))
        }
        _ => false,
    }
}
