//! Install-time PSO warm-up.
//!
//! A package carries the materials cook's PSO payload (`pso/pso_manifest.ron` and its blobs).
//! On first launch, or after a driver change, the game calls [`PsoWarmup::run`]: it walks the
//! PSO manifest, hands each entry to the renderer's pipeline cache through
//! [`PipelinePrewarm`], reports progress, and records that warm-up finished for this driver.
//! The next launch reads that record and skips the work.
//!
//! This module does not parse `PipelineDesc`. The PSO manifest is a RON list; each top-level
//! element is one entry, passed through as text. The RHI hook is one line:
//!
//! ```ignore
//! let mut prewarm = PrewarmFn::new(driver, |entry| cache.prewarm_entry(&entry.text));
//! ```
//!
//! `mer_materials::PsoPrewarmer::prewarm_entry` is that hook for the materials cook's payload
//! (manifest format 1, documented in `mer_materials::pso`); `tests/pso_warmup.rs` runs it.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Digest, PackageError, PackageManifest};

/// File name of the PSO manifest inside the payload folder.
pub const PSO_MANIFEST_FILE: &str = "pso_manifest.ron";

const RECORD_FORMAT: u32 = 1;
/// The record is rewritten after this many entries, so an interrupted warm-up resumes.
const SAVE_EVERY: u32 = 32;

/// One pipeline of the PSO manifest, as the materials cook wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PsoEntry {
    /// Position in the manifest.
    pub index: u32,
    /// blake3 of `text`. Failed entries are recorded by this key.
    pub key: Digest,
    /// The entry's RON text, without comments. The RHI parses it.
    pub text: String,
}

/// The adapter and driver a pipeline cache belongs to. A different value means the driver
/// blobs are stale and the warm-up runs again.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DriverId {
    /// Graphics API, such as `vulkan` or `d3d12`.
    pub backend: String,
    pub vendor: u32,
    pub device: u32,
    pub driver_version: String,
}

impl DriverId {
    pub fn fingerprint(&self) -> Digest {
        Digest::of_parts([
            self.backend.as_bytes(),
            &self.vendor.to_le_bytes(),
            &self.device.to_le_bytes(),
            self.driver_version.as_bytes(),
        ])
    }

    /// For logs: `vulkan 10de:2684 535.1`.
    pub fn label(&self) -> String {
        format!(
            "{} {:04x}:{:04x} {}",
            self.backend, self.vendor, self.device, self.driver_version
        )
    }
}

/// What the warm-up needs from the renderer's pipeline cache. The RHI implements it (or the
/// game, with [`PrewarmFn`]); packaging only does the bookkeeping.
pub trait PipelinePrewarm {
    /// The adapter and driver the cache compiles for.
    fn driver(&self) -> DriverId;
    /// Asks the cache to compile one manifest entry. An error is recorded and the walk
    /// continues; the renderer falls back for that pipeline at run time.
    fn prewarm(&mut self, entry: &PsoEntry) -> Result<(), String>;
    /// Called after the last entry. Waits for compiles still queued.
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// A [`PipelinePrewarm`] from a driver id and a closure.
pub struct PrewarmFn<F> {
    driver: DriverId,
    prewarm: F,
}

impl<F: FnMut(&PsoEntry) -> Result<(), String>> PrewarmFn<F> {
    pub fn new(driver: DriverId, prewarm: F) -> Self {
        Self { driver, prewarm }
    }
}

impl<F: FnMut(&PsoEntry) -> Result<(), String>> PipelinePrewarm for PrewarmFn<F> {
    fn driver(&self) -> DriverId {
        self.driver.clone()
    }

    fn prewarm(&mut self, entry: &PsoEntry) -> Result<(), String> {
        (self.prewarm)(entry)
    }
}

/// Progress, for a loading screen or the installer's own UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarmupProgress {
    pub done: u32,
    pub total: u32,
    pub failed: u32,
}

impl WarmupProgress {
    /// 0.0 to 1.0. An empty manifest is complete.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            1.0
        } else {
            self.done as f32 / self.total as f32
        }
    }
}

/// Why the warm-up has to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmupReason {
    FirstRun,
    DriverChanged,
    PayloadChanged,
    /// A previous run stopped after `done` entries; the next run resumes there.
    Interrupted {
        done: u32,
    },
    RecordUnreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmupStatus {
    /// Finished for this payload and this driver.
    Done,
    Needed(WarmupReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmupOutcome {
    Finished,
    /// The progress callback asked to stop. The record keeps the progress.
    Cancelled,
    /// Nothing to do: the record says this payload is warm for this driver.
    AlreadyDone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarmupReport {
    pub outcome: WarmupOutcome,
    pub total: u32,
    pub done: u32,
    /// Entries this run handed to the cache.
    pub prewarmed: u32,
    /// Keys of entries the cache could not compile, over every run of this payload.
    pub failed: Vec<Digest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct WarmupRecord {
    format: u32,
    payload: Digest,
    driver: Digest,
    driver_label: String,
    total: u32,
    done: u32,
    failed: Vec<Digest>,
    finished: bool,
}

/// An installed package's PSO payload that passed [`PsoWarmup::checked_install`].
#[derive(Clone, Debug)]
pub struct InstalledPayload {
    pub warmup: PsoWarmup,
    /// The payload folder, which the materials' prewarmer loads its blobs from.
    pub dir: PathBuf,
}

/// The warm-up for one PSO payload, with its record file.
#[derive(Clone, Debug)]
pub struct PsoWarmup {
    payload: Digest,
    entries: Vec<PsoEntry>,
    record: PathBuf,
}

impl PsoWarmup {
    /// `payload` is the payload hash from the verified manifest. `record` is a file in the
    /// player's cache folder, such as `<cache>/pso_warmup.ron`.
    pub fn new(
        payload: Digest,
        pso_manifest: &str,
        record: impl Into<PathBuf>,
    ) -> Result<Self, PackageError> {
        Ok(Self {
            payload,
            entries: pso_entries(pso_manifest)?,
            record: record.into(),
        })
    }

    /// The warm-up of an installed package, or `None` when it ships no PSO payload. Call it
    /// after [`crate::verify_install`], which checked the payload's bytes.
    pub fn from_install(
        root: &Path,
        manifest: &PackageManifest,
        record: impl Into<PathBuf>,
    ) -> Result<Option<Self>, PackageError> {
        let Some(pso) = &manifest.pso_payload else {
            return Ok(None);
        };
        let path = root.join(&pso.manifest);
        let text = std::fs::read_to_string(&path).map_err(|err| PackageError::io(&path, err))?;
        let warmup = Self::new(pso.hash, &text, record)?;
        if warmup.entries.len() != pso.entries as usize {
            return Err(PackageError::Warmup(format!(
                "{} has {} entries; the package manifest says {}",
                pso.manifest,
                warmup.entries.len(),
                pso.entries
            )));
        }
        Ok(Some(warmup))
    }

    /// The warm-up of the installed package at `root`, with its payload folder, once the
    /// package's files pass the first-launch check: it reads the manifest only when the
    /// manifest's own hash matches, and the payload only when every payload file's size and
    /// hash match the manifest. `None` when the package ships no PSO payload.
    ///
    /// It does not check the signature. A playtest package is signed with a key made on the CI
    /// runner and thrown away, so the game holds no key to trust; [`crate::verify_install`]
    /// checks a package against the keys a game ships.
    pub fn checked_install(
        root: &Path,
        record: impl Into<PathBuf>,
    ) -> Result<Option<InstalledPayload>, PackageError> {
        let path = root.join(crate::MANIFEST_FILE);
        let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
        let manifest = PackageManifest::from_bytes(&bytes)?;
        let Some(pso) = &manifest.pso_payload else {
            return Ok(None);
        };
        for file in manifest
            .files
            .iter()
            .filter(|f| f.role == crate::FileRole::Pso)
        {
            let (hash, size) = Digest::of_file(&root.join(&file.path))?;
            if hash != file.hash || size != file.size {
                return Err(PackageError::Warmup(format!(
                    "{} differs from the package manifest",
                    file.path
                )));
            }
        }
        let dir = root.join(&pso.dir);
        Ok(Self::from_install(root, &manifest, record)?
            .map(|warmup| InstalledPayload { warmup, dir }))
    }

    pub fn entries(&self) -> &[PsoEntry] {
        &self.entries
    }

    /// Whether the warm-up must run for `driver`.
    pub fn status(&self, driver: &DriverId) -> WarmupStatus {
        match self.read_record() {
            Ok(None) => WarmupStatus::Needed(WarmupReason::FirstRun),
            Err(_) => WarmupStatus::Needed(WarmupReason::RecordUnreadable),
            Ok(Some(record)) => self.status_of(&record, driver),
        }
    }

    fn status_of(&self, record: &WarmupRecord, driver: &DriverId) -> WarmupStatus {
        if record.payload != self.payload || record.total as usize != self.entries.len() {
            WarmupStatus::Needed(WarmupReason::PayloadChanged)
        } else if record.driver != driver.fingerprint() {
            WarmupStatus::Needed(WarmupReason::DriverChanged)
        } else if !record.finished {
            WarmupStatus::Needed(WarmupReason::Interrupted { done: record.done })
        } else {
            WarmupStatus::Done
        }
    }

    /// Runs the warm-up unless it is already done for this driver. Resumes an interrupted run.
    /// `progress` is called once before the first entry and after every entry; returning
    /// `ControlFlow::Break` stops early and keeps the progress for next time.
    pub fn run(
        &self,
        prewarm: &mut dyn PipelinePrewarm,
        progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
    ) -> Result<WarmupReport, PackageError> {
        let driver = prewarm.driver();
        let total = u32::try_from(self.entries.len())
            .map_err(|_| PackageError::Warmup("too many PSO entries".into()))?;
        let previous = self.read_record().ok().flatten();
        let status = match &previous {
            Some(record) => self.status_of(record, &driver),
            None => WarmupStatus::Needed(WarmupReason::FirstRun),
        };
        let mut record = WarmupRecord {
            format: RECORD_FORMAT,
            payload: self.payload,
            driver: driver.fingerprint(),
            driver_label: driver.label(),
            total,
            done: 0,
            failed: Vec::new(),
            finished: false,
        };
        match (status, previous) {
            (WarmupStatus::Done, Some(previous)) => {
                return Ok(WarmupReport {
                    outcome: WarmupOutcome::AlreadyDone,
                    total,
                    done: total,
                    prewarmed: 0,
                    failed: previous.failed,
                });
            }
            (WarmupStatus::Needed(WarmupReason::Interrupted { done }), Some(previous))
                if done <= total =>
            {
                record.done = done;
                record.failed = previous.failed;
            }
            _ => {}
        }
        let report = |record: &WarmupRecord, outcome, prewarmed| WarmupReport {
            outcome,
            total,
            done: record.done,
            prewarmed,
            failed: record.failed.clone(),
        };
        let snapshot = |record: &WarmupRecord| WarmupProgress {
            done: record.done,
            total,
            failed: record.failed.len() as u32,
        };
        if progress(&snapshot(&record)).is_break() {
            self.write_record(&record)?;
            return Ok(report(&record, WarmupOutcome::Cancelled, 0));
        }
        let mut prewarmed = 0;
        for entry in &self.entries[record.done as usize..] {
            if prewarm.prewarm(entry).is_err() {
                record.failed.push(entry.key);
            }
            record.done += 1;
            prewarmed += 1;
            if record.done.is_multiple_of(SAVE_EVERY) {
                self.write_record(&record)?;
            }
            if progress(&snapshot(&record)).is_break() {
                self.write_record(&record)?;
                return Ok(report(&record, WarmupOutcome::Cancelled, prewarmed));
            }
        }
        prewarm.finish().map_err(PackageError::Warmup)?;
        record.finished = true;
        self.write_record(&record)?;
        Ok(report(&record, WarmupOutcome::Finished, prewarmed))
    }

    fn read_record(&self) -> Result<Option<WarmupRecord>, PackageError> {
        let text = match std::fs::read_to_string(&self.record) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(PackageError::io(&self.record, err)),
        };
        let record: WarmupRecord = ron::from_str(&text)
            .map_err(|err| PackageError::format(self.record.display().to_string(), err))?;
        if record.format != RECORD_FORMAT {
            return Err(PackageError::format(
                self.record.display().to_string(),
                "unknown record format",
            ));
        }
        Ok(Some(record))
    }

    fn write_record(&self, record: &WarmupRecord) -> Result<(), PackageError> {
        let config = ron::ser::PrettyConfig::new()
            .new_line("\n")
            .indentor("    ")
            .struct_names(false);
        let text = ron::ser::to_string_pretty(record, config)
            .map_err(|err| PackageError::format("warm-up record", err))?;
        crate::write_atomic(&self.record, text.as_bytes())
    }
}

/// Splits a PSO manifest (a RON list) into its top-level entries, without parsing them.
/// Strings, raw strings, chars, nesting and comments are respected. Bad input is an error,
/// never a panic.
pub fn pso_entries(text: &str) -> Result<Vec<PsoEntry>, PackageError> {
    let items = split_ron_list(text).map_err(|why| {
        PackageError::Warmup(format!("{PSO_MANIFEST_FILE} is not a RON list: {why}"))
    })?;
    items
        .into_iter()
        .enumerate()
        .map(|(index, text)| {
            Ok(PsoEntry {
                index: u32::try_from(index)
                    .map_err(|_| PackageError::Warmup("too many PSO entries".into()))?,
                key: Digest::of(text.as_bytes()),
                text,
            })
        })
        .collect()
}

fn split_ron_list(text: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    skip_trivia(&chars, &mut at)?;
    if chars.get(at) != Some(&'[') {
        return Err("expected '['".into());
    }
    at += 1;
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    loop {
        let Some(&c) = chars.get(at) else {
            return Err("the list is not closed".into());
        };
        let next = chars.get(at + 1).copied();
        match c {
            '/' if next == Some('/') || next == Some('*') => {
                skip_comment(&chars, &mut at)?;
                current.push(' ');
                continue;
            }
            '"' => {
                copy_string(&chars, &mut at, &mut current)?;
                continue;
            }
            'r' if starts_raw_string(&chars, at) => {
                copy_raw_string(&chars, &mut at, &mut current)?;
                continue;
            }
            '\'' => {
                copy_char(&chars, &mut at, &mut current)?;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | '}' if depth == 0 => return Err(format!("unbalanced '{c}'")),
            ']' if depth == 0 => {
                // A trailing comma leaves an empty last item, which RON allows.
                let item = current.trim();
                if !item.is_empty() {
                    items.push(item.to_string());
                }
                at += 1;
                break;
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                let item = current.trim();
                if item.is_empty() {
                    return Err("empty entry".into());
                }
                items.push(item.to_string());
                current.clear();
                at += 1;
                continue;
            }
            _ => {}
        }
        current.push(c);
        at += 1;
    }
    skip_trivia(&chars, &mut at)?;
    if at != chars.len() {
        return Err("text after the list".into());
    }
    Ok(items)
}

/// Whitespace, comments and `#![...]` attributes.
fn skip_trivia(chars: &[char], at: &mut usize) -> Result<(), String> {
    loop {
        match (chars.get(*at), chars.get(*at + 1)) {
            (Some(c), _) if c.is_whitespace() => *at += 1,
            (Some('/'), Some('/' | '*')) => skip_comment(chars, at)?,
            (Some('#'), Some('!')) => {
                let mut depth = 0usize;
                *at += 2;
                loop {
                    match chars.get(*at) {
                        None => return Err("attribute is not closed".into()),
                        Some('[') => depth += 1,
                        Some(']') => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                *at += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    *at += 1;
                }
            }
            _ => return Ok(()),
        }
    }
}

/// A `//` line comment or a nested `/* */` block comment starting at `at`.
fn skip_comment(chars: &[char], at: &mut usize) -> Result<(), String> {
    if chars.get(*at + 1) == Some(&'/') {
        while chars.get(*at).is_some_and(|c| *c != '\n') {
            *at += 1;
        }
        return Ok(());
    }
    *at += 2;
    let mut depth = 1usize;
    while depth > 0 {
        match (chars.get(*at), chars.get(*at + 1)) {
            (None, _) => return Err("block comment is not closed".into()),
            (Some('/'), Some('*')) => {
                depth += 1;
                *at += 2;
            }
            (Some('*'), Some('/')) => {
                depth -= 1;
                *at += 2;
            }
            _ => *at += 1,
        }
    }
    Ok(())
}

fn copy_string(chars: &[char], at: &mut usize, out: &mut String) -> Result<(), String> {
    out.push('"');
    *at += 1;
    loop {
        match chars.get(*at) {
            None => return Err("string is not closed".into()),
            Some('\\') => {
                out.push('\\');
                let escaped = chars.get(*at + 1).ok_or("string is not closed")?;
                out.push(*escaped);
                *at += 2;
            }
            Some('"') => {
                out.push('"');
                *at += 1;
                return Ok(());
            }
            Some(c) => {
                out.push(*c);
                *at += 1;
            }
        }
    }
}

fn copy_char(chars: &[char], at: &mut usize, out: &mut String) -> Result<(), String> {
    out.push('\'');
    *at += 1;
    loop {
        match chars.get(*at) {
            None => return Err("char is not closed".into()),
            Some('\\') => {
                out.push('\\');
                let escaped = chars.get(*at + 1).ok_or("char is not closed")?;
                out.push(*escaped);
                *at += 2;
            }
            Some('\'') => {
                out.push('\'');
                *at += 1;
                return Ok(());
            }
            Some(c) => {
                out.push(*c);
                *at += 1;
            }
        }
    }
}

/// `r"..."` or `r#"..."#`, where the `r` does not end an identifier (`br` byte strings too).
fn starts_raw_string(chars: &[char], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|i| chars.get(i)).copied();
    let prefix_ok = match before {
        Some('b') => at < 2 || !chars.get(at - 2).is_some_and(|c| is_ident(*c)),
        Some(c) => !is_ident(c),
        None => true,
    };
    let mut probe = at + 1;
    while chars.get(probe) == Some(&'#') {
        probe += 1;
    }
    prefix_ok && chars.get(probe) == Some(&'"')
}

fn copy_raw_string(chars: &[char], at: &mut usize, out: &mut String) -> Result<(), String> {
    out.push('r');
    *at += 1;
    let mut hashes = 0;
    while chars.get(*at) == Some(&'#') {
        hashes += 1;
        out.push('#');
        *at += 1;
    }
    out.push('"');
    *at += 1;
    loop {
        match chars.get(*at) {
            None => return Err("raw string is not closed".into()),
            Some('"') if (1..=hashes).all(|i| chars.get(*at + i) == Some(&'#')) => {
                out.push('"');
                *at += 1;
                for _ in 0..hashes {
                    out.push('#');
                    *at += 1;
                }
                return Ok(());
            }
            Some(c) => {
                out.push(*c);
                *at += 1;
            }
        }
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const MANIFEST: &str = r##"#![enable(implicit_some)]
// Pipelines for the fixture scene.
[
    PipelineDesc(vs: "a, b", fs: "c]", blend: Alpha), // trailing comment
    PipelineDesc(vs: r#"raw "quoted" ]"#, depth: (test: true, write: false)),
    /* a block /* nested */ comment */ PipelineDesc(vs: "esc \" ,", sep: ','),
    [1, 2, 3],
]
"##;

    fn driver(version: &str) -> DriverId {
        DriverId {
            backend: "vulkan".into(),
            vendor: 0x10de,
            device: 0x2684,
            driver_version: version.into(),
        }
    }

    fn temp_record(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mer-package-warmup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn manifest_entries_split_at_top_level_only() {
        let entries = pso_entries(MANIFEST).unwrap();
        let texts: Vec<&str> = entries.iter().map(|entry| entry.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                r#"PipelineDesc(vs: "a, b", fs: "c]", blend: Alpha)"#,
                r##"PipelineDesc(vs: r#"raw "quoted" ]"#, depth: (test: true, write: false))"##,
                r#"PipelineDesc(vs: "esc \" ,", sep: ',')"#,
                "[1, 2, 3]",
            ]
        );
        assert_eq!(entries[2].index, 2);
        assert_eq!(entries[0].key, Digest::of(texts[0].as_bytes()));
        assert!(pso_entries("[]").unwrap().is_empty());
        assert!(pso_entries("  [ ]  // done").unwrap().is_empty());
        for bad in [
            "",
            "(a: 1)",
            "[a, , b]",
            "[(a]",
            "[a",
            "[\"open]",
            "[a] b",
            "[/* open ]",
            "[a)]",
            "[r#\"x\"]",
        ] {
            assert!(pso_entries(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn warmup_runs_records_and_skips_on_the_same_driver() {
        let record = temp_record("first.ron");
        let warmup = PsoWarmup::new(Digest::of(b"payload"), MANIFEST, &record).unwrap();
        assert_eq!(
            warmup.status(&driver("1.0")),
            WarmupStatus::Needed(WarmupReason::FirstRun)
        );
        let seen = RefCell::new(Vec::new());
        let mut prewarm = PrewarmFn::new(driver("1.0"), |entry: &PsoEntry| {
            seen.borrow_mut().push(entry.index);
            if entry.index == 3 {
                Err("no such shader".into())
            } else {
                Ok(())
            }
        });
        let mut steps = Vec::new();
        let report = warmup
            .run(&mut prewarm, &mut |progress| {
                steps.push((progress.done, progress.failed));
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(*seen.borrow(), [0, 1, 2, 3]);
        assert_eq!(steps, [(0, 0), (1, 0), (2, 0), (3, 0), (4, 1)]);
        assert_eq!(report.outcome, WarmupOutcome::Finished);
        assert_eq!(report.failed, [warmup.entries()[3].key]);
        assert_eq!(warmup.status(&driver("1.0")), WarmupStatus::Done);

        let again = warmup
            .run(&mut prewarm, &mut |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(again.outcome, WarmupOutcome::AlreadyDone);
        assert_eq!(again.prewarmed, 0);
        assert_eq!(seen.borrow().len(), 4);

        assert_eq!(
            warmup.status(&driver("2.0")),
            WarmupStatus::Needed(WarmupReason::DriverChanged)
        );
        let changed = PsoWarmup::new(Digest::of(b"new payload"), MANIFEST, &record).unwrap();
        assert_eq!(
            changed.status(&driver("1.0")),
            WarmupStatus::Needed(WarmupReason::PayloadChanged)
        );
    }

    #[test]
    fn a_cancelled_warmup_resumes_where_it_stopped() {
        let record = temp_record("resume.ron");
        let warmup = PsoWarmup::new(Digest::of(b"payload"), MANIFEST, &record).unwrap();
        let calls = RefCell::new(Vec::new());
        let mut prewarm = PrewarmFn::new(driver("1.0"), |entry: &PsoEntry| {
            calls.borrow_mut().push(entry.index);
            Ok(())
        });
        let report = warmup
            .run(&mut prewarm, &mut |progress| {
                if progress.done == 2 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
            .unwrap();
        assert_eq!(report.outcome, WarmupOutcome::Cancelled);
        assert_eq!(
            warmup.status(&driver("1.0")),
            WarmupStatus::Needed(WarmupReason::Interrupted { done: 2 })
        );
        let finished = warmup
            .run(&mut prewarm, &mut |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(finished.outcome, WarmupOutcome::Finished);
        assert_eq!(finished.prewarmed, 2);
        assert_eq!(*calls.borrow(), [0, 1, 2, 3]);

        std::fs::write(&record, "not a record").unwrap();
        assert_eq!(
            warmup.status(&driver("1.0")),
            WarmupStatus::Needed(WarmupReason::RecordUnreadable)
        );
    }

    #[test]
    fn a_failed_finish_does_not_mark_the_driver_warm() {
        struct Stuck;
        impl PipelinePrewarm for Stuck {
            fn driver(&self) -> DriverId {
                driver("1.0")
            }
            fn prewarm(&mut self, _: &PsoEntry) -> Result<(), String> {
                Ok(())
            }
            fn finish(&mut self) -> Result<(), String> {
                Err("device lost".into())
            }
        }
        let record = temp_record("stuck.ron");
        let warmup = PsoWarmup::new(Digest::of(b"payload"), MANIFEST, &record).unwrap();
        assert!(matches!(
            warmup.run(&mut Stuck, &mut |_| ControlFlow::Continue(())),
            Err(PackageError::Warmup(_))
        ));
        assert_ne!(warmup.status(&driver("1.0")), WarmupStatus::Done);
        let empty = PsoWarmup::new(Digest::of(b"empty"), "[]", temp_record("empty.ron")).unwrap();
        let mut progress = Vec::new();
        let report = empty
            .run(
                &mut PrewarmFn::new(driver("1.0"), |_: &PsoEntry| Ok(())),
                &mut |p| {
                    progress.push(p.fraction());
                    ControlFlow::Continue(())
                },
            )
            .unwrap();
        assert_eq!(report.outcome, WarmupOutcome::Finished);
        assert_eq!(progress, [1.0]);
    }
}
