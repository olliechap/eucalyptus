//! Pre-submit validation. Each [`Check`] looks at a changelist and says what it found; errors
//! block the submit, warnings do not. The standard set checks the files, hard locks, Git LFS,
//! provenance, the changed assets (through the asset pipeline's readers and the asset
//! database's `validate`), and runs each command the `collab.submit_checks` setting names.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, UNIX_EPOCH};

use euc_asset_db::{AssetId, ValidationIssue};
use euc_asset_pipeline::{decode_png, decode_ron, decode_wav, AssetFormat, SourceLoader};
use euc_io::{DirMount, Vfs};

use crate::changelist::{Changelist, Finding, ReviewState, Severity, Validation, ValidationState};
use crate::locks::{now, LockInfo};
use crate::paths::{repo_path, slash};
use crate::policy::CollabPolicy;
use crate::trailers;
use crate::vcs::{Change, FileStatus};

/// What a check may look at.
pub struct CheckContext<'a> {
    /// The repository's root on disk.
    pub root: &'a Path,
    pub changelist: &'a Changelist,
    /// Every changed file in the working tree.
    pub status: &'a [FileStatus],
    /// Locks as last seen.
    pub locks: &'a [LockInfo],
    pub policy: &'a CollabPolicy,
    /// The person or agent submitting. Locks they hold, or the changelist's authors hold, are
    /// theirs to submit under.
    pub me: &'a str,
    /// The patterns `.gitattributes` sends to Git LFS, when LFS is installed.
    pub lfs_patterns: Option<&'a [String]>,
}

/// One pre-submit check.
pub trait Check: Send + Sync {
    /// A short name, such as `locks` or `cargo test`.
    fn name(&self) -> String;
    /// What it does, for a person to read before it runs.
    fn describe(&self) -> String;
    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding>;
}

fn finding(check: &str, severity: Severity, path: Option<&Path>, message: String) -> Finding {
    Finding {
        check: check.to_string(),
        severity,
        path: path.map(Path::to_path_buf),
        message,
    }
}

/// The files themselves: there are some, each is inside the repository, still changed and not
/// in conflict, and an agent's changelist is not larger than `collab.agent_max_cl_files`.
pub struct FilesCheck;

impl Check for FilesCheck {
    fn name(&self) -> String {
        "files".into()
    }

    fn describe(&self) -> String {
        "Checks every file is still changed, not in conflict, and inside the repository.".into()
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let name = self.name();
        let cl = cx.changelist;
        let mut out = Vec::new();
        if cl.files.is_empty() {
            out.push(finding(
                &name,
                Severity::Error,
                None,
                "There are no files to submit.".into(),
            ));
        }
        for path in &cl.files {
            if let Err(err) = repo_path(path) {
                out.push(finding(&name, Severity::Error, Some(path), err.to_string()));
                continue;
            }
            match cx.status.iter().find(|file| &file.path == path) {
                None => out.push(finding(
                    &name,
                    Severity::Warning,
                    Some(path),
                    "Not changed any more, so it adds nothing to the commit.".into(),
                )),
                Some(file) if file.change() == Change::Conflicted => out.push(finding(
                    &name,
                    Severity::Error,
                    Some(path),
                    "Still in conflict after a sync. Fix the file, then validate again.".into(),
                )),
                Some(_) => {}
            }
        }
        if cl.is_agent() && cl.files.len() > cx.policy.agent_max_cl_files {
            out.push(finding(
                &name,
                Severity::Error,
                None,
                format!(
                    "An agent's changelist may hold {} files (the agent changelist size setting); this one has {}.",
                    cx.policy.agent_max_cl_files,
                    cl.files.len()
                ),
            ));
        }
        out
    }
}

/// Hard locks: a file matching the hard-lock patterns must be locked by the submitter or by one
/// of the changelist's authors, and never by someone else.
pub struct LockCheck;

impl Check for LockCheck {
    fn name(&self) -> String {
        "locks".into()
    }

    fn describe(&self) -> String {
        "Checks that files needing a hard lock are locked by you, not by someone else.".into()
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let name = self.name();
        let ours = |owner: &str| {
            owner == cx.me
                || cx
                    .changelist
                    .authors
                    .iter()
                    .any(|author| author.display_name == owner)
        };
        let mut out = Vec::new();
        for path in &cx.changelist.files {
            if !cx.policy.hard_locked(path) {
                continue;
            }
            match cx.locks.iter().find(|lock| &lock.path == path) {
                Some(lock) if lock.mine || ours(&lock.owner) => {}
                Some(lock) => out.push(finding(
                    &name,
                    Severity::Error,
                    Some(path),
                    format!(
                        "Locked by {} ({}). Only the holder can submit it.",
                        lock.owner,
                        lock.kind.label()
                    ),
                )),
                None => out.push(finding(
                    &name,
                    Severity::Error,
                    Some(path),
                    "Needs a hard lock before it is submitted, so nobody else edits it at the same time. Lock it, then submit."
                        .into(),
                )),
            }
        }
        out
    }
}

/// Git LFS: a file matching the hard-lock patterns should be stored in LFS when LFS is in use.
pub struct LfsCheck;

impl Check for LfsCheck {
    fn name(&self) -> String {
        "lfs".into()
    }

    fn describe(&self) -> String {
        "Checks that binary files needing a hard lock are stored in Git LFS.".into()
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let Some(tracked) = cx.lfs_patterns else {
            return Vec::new();
        };
        cx.changelist
            .files
            .iter()
            .filter(|path| cx.policy.hard_locked(path))
            .filter(|path| {
                let text = slash(path);
                !tracked
                    .iter()
                    .any(|pattern| crate::paths::pattern_matches(pattern, &text))
            })
            .map(|path| {
                finding(
                    &self.name(),
                    Severity::Warning,
                    Some(path),
                    "Matches a hard-lock pattern but .gitattributes does not store it in Git LFS. Track the patterns in LFS first.".into(),
                )
            })
            .collect()
    }
}

/// Provenance: a description, well-formed trailers, and for an agent's changelist its task,
/// run and harness trailers and a person's approval on the task.
pub struct ProvenanceCheck;

impl Check for ProvenanceCheck {
    fn name(&self) -> String {
        "provenance".into()
    }

    fn describe(&self) -> String {
        "Checks the description and the Eucalyptus trailers; an agent's work needs its task marked done by a person.".into()
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let name = self.name();
        let cl = cx.changelist;
        let mut out = Vec::new();
        if cl.description.trim().is_empty() {
            out.push(finding(
                &name,
                Severity::Error,
                None,
                "Write a description: it becomes the commit message.".into(),
            ));
        }
        for (key, value) in &cl.trailers {
            if let Err(err) = trailers::check(key, value) {
                out.push(finding(&name, Severity::Error, None, err));
            }
        }
        let has = |key: &str| cl.trailers.iter().any(|(name, _)| name == key);
        if cl.task.is_some() && !has(trailers::TASK) {
            out.push(finding(
                &name,
                Severity::Warning,
                None,
                format!(
                    "It belongs to a task but has no {} trailer.",
                    trailers::TASK
                ),
            ));
        }
        if cl.is_agent() {
            if !has(trailers::TASK) {
                out.push(finding(
                    &name,
                    Severity::Error,
                    None,
                    format!(
                        "An agent's changelist needs a {} trailer naming its task.",
                        trailers::TASK
                    ),
                ));
            }
            if !has(trailers::RUN) && !has(trailers::HARNESS) {
                out.push(finding(
                    &name,
                    Severity::Warning,
                    None,
                    "No run or harness trailer, so the history will not say which agent made it."
                        .into(),
                ));
            }
            if !matches!(cl.review, ReviewState::Approved { .. }) {
                let task = cl.task.as_deref().map_or_else(
                    || "its task".to_string(),
                    |task| format!("task #{}", task.trim_start_matches("T-")),
                );
                out.push(finding(
                    &name,
                    Severity::Error,
                    None,
                    format!("An agent's work is submitted after a person marks {task} done."),
                ));
            }
        }
        out
    }
}

/// The changed assets: each image, sound, mesh and RON file must read with the asset
/// pipeline's readers, and the asset database must find no missing dependency.
pub struct AssetCheck;

/// Files larger than this are not read by [`AssetCheck`].
const MAX_ASSET_BYTES: u64 = 256 << 20;

impl Check for AssetCheck {
    fn name(&self) -> String {
        "assets".into()
    }

    fn describe(&self) -> String {
        "Reads each changed image, sound, mesh and RON file, and checks meshes find their buffers."
            .into()
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let name = self.name();
        let vfs = Vfs::new();
        vfs.mount(Box::new(DirMount::new(cx.root)), 0);
        let mut loader = SourceLoader::new();
        let mut out = Vec::new();
        let mut paths: BTreeMap<AssetId, PathBuf> = BTreeMap::new();
        for path in &cx.changelist.files {
            let Some(format) = AssetFormat::of(path) else {
                continue;
            };
            let Ok(text) = repo_path(path) else {
                continue;
            };
            let full = cx.root.join(path);
            let Ok(meta) = std::fs::metadata(&full) else {
                // Deleted: nothing to read.
                continue;
            };
            if meta.len() > MAX_ASSET_BYTES {
                continue;
            }
            paths.insert(AssetId::from_path(&text), path.clone());
            let read = || std::fs::read(&full).map_err(|err| err.to_string());
            let problem = match format {
                AssetFormat::Png => read()
                    .and_then(|bytes| decode_png(&bytes).map_err(|err| err.to_string()))
                    .err()
                    .map(|err| format!("Does not read as a PNG image: {err}")),
                AssetFormat::Wav => read()
                    .and_then(|bytes| decode_wav(&bytes).map_err(|err| err.to_string()))
                    .err()
                    .map(|err| format!("Does not read as WAV audio: {err}")),
                AssetFormat::Gltf => loader
                    .load_mesh(&vfs, &text)
                    .err()
                    .map(|err| format!("Does not read as a glTF mesh: {err}")),
                format if format.is_ron() => read()
                    .and_then(|bytes| {
                        decode_ron::<serde::de::IgnoredAny>(&bytes).map_err(|err| err.to_string())
                    })
                    .err()
                    .map(|err| format!("Does not read as RON: {err}")),
                _ => None,
            };
            if let Some(message) = problem {
                out.push(finding(&name, Severity::Error, Some(path), message));
            }
        }
        for issue in loader.db.validate() {
            if let ValidationIssue::MissingDependency { parent, .. } = issue {
                out.push(finding(
                    &name,
                    Severity::Error,
                    paths.get(&parent).map(PathBuf::as_path),
                    "Needs a file the asset database cannot find.".into(),
                ));
            }
        }
        out
    }
}

/// A command from the `collab.submit_checks` setting, run in the repository root without a
/// shell. A non-zero exit is an error with the end of its output.
pub struct CommandCheck {
    pub argv: Vec<String>,
    pub timeout: Duration,
}

/// How long a submit check may run before it is stopped.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Lines of output a failed command keeps in its finding.
const TAIL_LINES: usize = 12;

impl CommandCheck {
    pub fn new(argv: Vec<String>) -> Self {
        Self {
            argv,
            timeout: COMMAND_TIMEOUT,
        }
    }

    fn line(&self) -> String {
        self.argv
            .iter()
            .map(|word| {
                if word.contains(char::is_whitespace) {
                    format!("\"{word}\"")
                } else {
                    word.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl Check for CommandCheck {
    fn name(&self) -> String {
        self.argv
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn describe(&self) -> String {
        format!("Runs {} in the project folder.", self.line())
    }

    fn run(&self, cx: &CheckContext<'_>) -> Vec<Finding> {
        let name = self.name();
        let fail = |message: String| vec![finding(&name, Severity::Error, None, message)];
        let Some((program, args)) = self.argv.split_first() else {
            return Vec::new();
        };
        // A relative program with a folder in it is the project's own script.
        let program_path = Path::new(program);
        let program = if program_path.is_relative() && program.contains(['/', '\\']) {
            cx.root.join(program_path)
        } else {
            program_path.to_path_buf()
        };
        let child = Command::new(&program)
            .args(args)
            .current_dir(cx.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(err) => return fail(format!("Could not start {}: {err}", self.line())),
        };
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut bytes);
                }
                bytes
            })
        };
        let out = drain(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let err = drain(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if started.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => return fail(format!("{} stopped: {error}", self.line())),
            }
        };
        let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
        text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
        let tail: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let tail = tail[tail.len().saturating_sub(TAIL_LINES)..].join("\n");
        match status {
            None => fail(format!(
                "{} ran longer than {} min and was stopped.",
                self.line(),
                self.timeout.as_secs() / 60
            )),
            Some(status) if status.success() => Vec::new(),
            Some(status) => fail(format!(
                "{} failed ({}).{}",
                self.line(),
                status
                    .code()
                    .map_or("stopped".to_string(), |code| format!("exit code {code}")),
                if tail.is_empty() {
                    String::new()
                } else {
                    format!("\n{tail}")
                }
            )),
        }
    }
}

/// The checks every submit runs, then the policy's commands.
pub fn standard_checks(policy: &CollabPolicy) -> Vec<Box<dyn Check>> {
    let mut checks: Vec<Box<dyn Check>> = vec![
        Box::new(FilesCheck),
        Box::new(ProvenanceCheck),
        Box::new(LockCheck),
        Box::new(LfsCheck),
        Box::new(AssetCheck),
    ];
    checks.extend(
        policy
            .submit_checks
            .iter()
            .map(|argv| Box::new(CommandCheck::new(argv.clone())) as Box<dyn Check>),
    );
    checks
}

/// Runs `checks` in order, telling `progress` which one starts. Passes when no finding is an
/// error.
pub fn validate(
    cx: &CheckContext<'_>,
    checks: &[Box<dyn Check>],
    mut progress: impl FnMut(usize, &str),
) -> ValidationState {
    let mut findings = Vec::new();
    for (at, check) in checks.iter().enumerate() {
        progress(at, &check.name());
        findings.extend(check.run(cx));
    }
    let done = Validation {
        findings,
        fingerprint: fingerprint(cx.root, &cx.changelist.files),
        at: now(),
    };
    if done
        .findings
        .iter()
        .any(|finding| finding.severity == Severity::Error)
    {
        ValidationState::Failed(done)
    } else {
        ValidationState::Passed(done)
    }
}

/// A hash of the files' names, sizes and times, to tell when a validation is out of date.
pub fn fingerprint(root: &Path, files: &[PathBuf]) -> u64 {
    let mut sorted: Vec<&PathBuf> = files.iter().collect();
    sorted.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for path in sorted {
        eat(slash(path).as_bytes());
        match std::fs::metadata(root.join(path)) {
            Ok(meta) => {
                eat(&meta.len().to_le_bytes());
                let time = meta
                    .modified()
                    .ok()
                    .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |since| since.as_nanos());
                eat(&time.to_le_bytes());
            }
            Err(_) => eat(b"gone"),
        }
        eat(&[0]);
    }
    hash
}

/// True when a finished validation still describes the files as they are now.
pub fn current(state: &ValidationState, root: &Path, files: &[PathBuf]) -> bool {
    state
        .done()
        .is_some_and(|done| done.fingerprint == fingerprint(root, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changelist::{ChangelistId, Participant};
    use crate::locks::LockKind;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-collab-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn changed(path: &str) -> FileStatus {
        FileStatus {
            path: path.into(),
            from: None,
            staged: None,
            unstaged: Some(Change::Modified),
        }
    }

    fn lock(path: &str, owner: &str, mine: bool) -> LockInfo {
        LockInfo {
            path: path.into(),
            owner: owner.into(),
            since: Some(1),
            kind: LockKind::Local,
            id: None,
            mine,
        }
    }

    #[test]
    fn locks_block_files_held_by_someone_else() {
        let policy = CollabPolicy::default();
        let mut cl = Changelist::new(ChangelistId(1), "Rocks");
        cl.files = vec![
            "art/a.mtex".into(),
            "art/b.mtex".into(),
            "art/c.mtex".into(),
            "src/x.rs".into(),
        ];
        let status: Vec<FileStatus> = cl.files.iter().map(|p| changed(&slash(p))).collect();
        let locks = [
            lock("art/a.mtex", "Sam", true),
            lock("art/b.mtex", "Ollie", false),
        ];
        let cx = CheckContext {
            root: Path::new("."),
            changelist: &cl,
            status: &status,
            locks: &locks,
            policy: &policy,
            me: "Sam",
            lfs_patterns: Some(&["*.png".to_string()]),
        };
        let found = LockCheck.run(&cx);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].message.contains("Locked by Ollie"));
        assert_eq!(found[1].path.as_deref(), Some(Path::new("art/c.mtex")));
        assert!(found.iter().all(|f| f.severity == Severity::Error));
        let lfs = LfsCheck.run(&cx);
        assert_eq!(lfs.len(), 3);
        assert!(LfsCheck
            .run(&CheckContext {
                lfs_patterns: None,
                ..cx
            })
            .is_empty());
    }

    #[test]
    fn an_agents_changelist_needs_provenance_approval_and_a_size_limit() {
        let policy = CollabPolicy {
            agent_max_cl_files: 1,
            ..CollabPolicy::default()
        };
        let mut cl = Changelist::new(ChangelistId(2), "Dress the crane");
        cl.authors
            .push(Participant::agent("claude-code", Some("R-12-01")));
        cl.task = Some("12".into());
        cl.files = vec!["a.ron".into(), "b.ron".into()];
        let status = [changed("a.ron")];
        let cx = |cl: &Changelist| -> (Vec<Finding>, Vec<Finding>) {
            let cx = CheckContext {
                root: Path::new("."),
                changelist: cl,
                status: &status,
                locks: &[],
                policy: &policy,
                me: "Sam",
                lfs_patterns: None,
            };
            (ProvenanceCheck.run(&cx), FilesCheck.run(&cx))
        };
        let (provenance, files) = cx(&cl);
        assert!(provenance
            .iter()
            .any(|f| f.message.contains("needs a Eucalyptus-Task")));
        assert!(provenance
            .iter()
            .any(|f| f.message.contains("marks task #12 done")));
        assert!(files.iter().any(|f| f.message.contains("may hold 1 files")));
        assert!(files
            .iter()
            .any(|f| f.severity == Severity::Warning
                && f.path.as_deref() == Some(Path::new("b.ron"))));
        cl.trailers = trailers::Provenance {
            task: "12".into(),
            run: Some("R-12-01".into()),
            harness: Some("claude-code".into()),
            approved_by: Some("Sam".into()),
        }
        .trailers();
        cl.review = ReviewState::Approved { by: "Sam".into() };
        let (provenance, _) = cx(&cl);
        assert!(provenance.is_empty(), "{provenance:?}");
    }

    #[test]
    fn assets_must_read_and_commands_must_pass() {
        let root = temp("assets-check");
        std::fs::create_dir_all(root.join("art")).unwrap();
        std::fs::write(root.join("art/bad.png"), b"not a png").unwrap();
        std::fs::write(root.join("art/good.ron"), "(a: 1)").unwrap();
        std::fs::write(root.join("art/bad.ron"), "(a: ").unwrap();
        std::fs::write(
            root.join("art/box.gltf"),
            r#"{"buffers":[{"uri":"missing.bin","byteLength":4}]}"#,
        )
        .unwrap();
        let mut cl = Changelist::new(ChangelistId(3), "Art");
        cl.files = [
            "art/bad.png",
            "art/good.ron",
            "art/bad.ron",
            "art/box.gltf",
            "art/gone.png",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let policy = CollabPolicy::default();
        let cx = CheckContext {
            root: &root,
            changelist: &cl,
            status: &[],
            locks: &[],
            policy: &policy,
            me: "Sam",
            lfs_patterns: None,
        };
        let found = AssetCheck.run(&cx);
        let paths: Vec<String> = found
            .iter()
            .filter_map(|f| f.path.as_deref().map(slash))
            .collect();
        assert!(paths.contains(&"art/bad.png".to_string()), "{found:?}");
        assert!(paths.contains(&"art/bad.ron".to_string()), "{found:?}");
        assert!(paths.contains(&"art/box.gltf".to_string()), "{found:?}");
        assert!(!paths.contains(&"art/good.ron".to_string()), "{found:?}");

        #[cfg(unix)]
        {
            let pass = CommandCheck::new(vec!["true".into()]);
            assert!(pass.run(&cx).is_empty());
            let failing = CommandCheck::new(vec![
                "sh".into(),
                "-c".into(),
                "echo first; echo last words >&2; exit 3".into(),
            ]);
            let found = failing.run(&cx);
            assert_eq!(found.len(), 1);
            assert!(
                found[0].message.contains("exit code 3"),
                "{}",
                found[0].message
            );
            assert!(found[0].message.contains("last words"));
            let slow = CommandCheck {
                argv: vec!["sleep".into(), "5".into()],
                timeout: Duration::from_millis(200),
            };
            assert!(slow.run(&cx)[0].message.contains("was stopped"));
        }
        let missing = CommandCheck::new(vec!["no-such-program-anywhere".into()]);
        assert!(missing.run(&cx)[0].message.contains("Could not start"));
        assert_eq!(missing.name(), "no-such-program-anywhere");

        let state = validate(&cx, &standard_checks(&policy), |_, _| {});
        assert!(matches!(state, ValidationState::Failed(_)));
        assert!(current(&state, &root, &cl.files));
        std::fs::write(root.join("art/good.ron"), "(a: 2, b: 3)").unwrap();
        assert!(!current(&state, &root, &cl.files));
        let _ = std::fs::remove_dir_all(&root);
    }
}
