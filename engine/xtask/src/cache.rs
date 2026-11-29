//! `xtask cache`: warm target snapshots and the sccache switch (BUILD-10).
//!
//! A snapshot is a target folder saved under a key ([`key`]) in a cache folder on this machine,
//! so a new worktree, a fresh clone or a `rm -rf target` before the gate starts warm. Nothing
//! here may give a stale build: when anything that changes outputs differs, restore misses.
//!
//! A third-party (registry or git) unit's sources are fixed by the key's lock file (checksums and
//! commits), so those units are always restored, with their own times; Cargo still compares them
//! with the sources under `CARGO_HOME`. A workspace (path) unit is judged by file times alone, and
//! its test binaries carry the checkout's absolute paths, so those are restored only into the
//! same folder with the same source tree, and only the units Cargo would have judged fresh when
//! the snapshot was taken, with every input a file of the tree or under the target, Cargo's home
//! or the toolchain. They get the restore time, so Cargo finds them newer
//! than their sources. Everything else Cargo builds again. See the module spec's BUILD-10 notes.

pub mod archive;
pub mod key;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::target_guard;
use archive::{Entry, Source};
use key::{KeyInputs, SourceTree};

pub const USAGE: &str = "cargo run -p xtask -- cache snapshot|restore [--replace] [--require]|prune [--keep N] [--max-gib N]|status|env [--target-dir <dir>] [--workspace <dir>]";

/// Top-level target folders that are outputs or scratch, not build state.
const SKIPPED_TOP: &[&str] = &[
    "tmp",
    "ci",
    "ci-debug",
    "hot",
    "build-times",
    "package",
    "doc",
    "nextest",
    "codegen",
    "schemas",
    target_guard::MARKER,
];

/// The cache folder: `EUC_CACHE_DIR`, else the platform's user cache folder + `eucalyptus`.
pub fn cache_root() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    var("EUC_CACHE_DIR")
        .or_else(|| var("XDG_CACHE_HOME").map(|d| d.join("eucalyptus")))
        .or_else(|| var("LOCALAPPDATA").map(|d| d.join("eucalyptus")))
        .or_else(|| var("HOME").map(|d| d.join(".cache").join("eucalyptus")))
}

/// How many snapshots and how many bytes the cache folder keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub keep: usize,
    pub max_bytes: u64,
}

impl Limits {
    pub fn from_settings(s: &euc_build::BuildSettings) -> Self {
        Self {
            keep: usize::from(s.snapshot_keep.max(1)),
            max_bytes: u64::from(s.snapshot_max_gib.max(1)) << 30,
        }
    }
}

/// The index of a snapshot, `index.json` in its folder.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Index {
    pub format: u32,
    /// Unique per snapshot; also in its lock file, so a reader can tell it read the one it
    /// locked.
    pub id: String,
    pub key: String,
    pub created_secs: u64,
    /// The workspace folder it was taken in, canonical.
    pub workspace: String,
    /// The source tree's hash, when the checkout is a git checkout.
    pub tree: Option<String>,
    /// Folders to make, with whether each is a workspace unit's.
    pub dirs: Vec<(String, bool)>,
    pub files: Vec<Entry>,
    pub raw_bytes: u64,
    pub packed_bytes: u64,
    pub workspace_units: usize,
    pub kept_workspace_units: usize,
}

/// What a snapshot or restore works on.
pub struct Ctx {
    /// The Cargo workspace folder, canonical.
    pub workspace: PathBuf,
    pub target: PathBuf,
    pub cache: PathBuf,
    pub limits: Limits,
    pub key_text: String,
    pub tree: Option<SourceTree>,
    /// Path packages (workspace members and any other path dependency), name to folder.
    pub path_packages: BTreeMap<String, PathBuf>,
    /// Besides the source tree's own files, where a workspace unit may read files and still be
    /// kept: the target, Cargo's home and the toolchain. A file in the checkout that git ignores
    /// is outside the tree's hash, so a unit that reads one is not kept.
    pub allowed_roots: Vec<PathBuf>,
    pub threads: usize,
}

impl Ctx {
    /// The context for the workspace at `workspace` on this machine.
    pub fn gather(workspace: &Path, target: Option<PathBuf>) -> Result<Self, String> {
        let workspace = workspace
            .canonicalize()
            .map_err(|e| format!("{}: {e}", workspace.display()))?;
        let target = target.unwrap_or_else(|| target_guard::target_dir(&workspace));
        let cache = cache_root().ok_or("no cache folder: set EUC_CACHE_DIR")?;
        let settings = euc_build::BuildSettings::load(&workspace.join(".."));
        let tree = SourceTree::of(&workspace);
        let checkout = tree
            .as_ref()
            .map_or(workspace.as_path(), |t| t.root.as_path());
        let key_text = KeyInputs::gather(&workspace, checkout)?.text();
        let path_packages = path_packages(&workspace).unwrap_or_default();
        let mut allowed_roots = Vec::new();
        allowed_roots.push(target.canonicalize().unwrap_or_else(|_| target.clone()));
        if let Some(home) = key::cargo_home() {
            allowed_roots.push(home.canonicalize().unwrap_or(home));
        }
        if let Some(sysroot) = sysroot(&workspace) {
            allowed_roots.push(sysroot);
        }
        Ok(Self {
            workspace,
            target,
            cache,
            limits: Limits::from_settings(&settings),
            key_text,
            tree,
            path_packages,
            allowed_roots,
            threads: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
        })
    }

    pub fn key(&self) -> String {
        key::key_of(&self.key_text)
    }

    fn snapshots(&self) -> PathBuf {
        self.cache.join("snapshots")
    }
}

/// The path packages of the workspace's resolve, from `cargo metadata`.
fn path_packages(workspace: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut out = None;
    for offline in [true, false] {
        let mut cmd = std::process::Command::new(&cargo);
        cmd.args(["metadata", "--format-version", "1"])
            .current_dir(workspace);
        if offline {
            cmd.arg("--offline");
        }
        if let Ok(o) = cmd.output()
            && o.status.success()
        {
            out = Some(o.stdout);
            break;
        }
    }
    let out = out.ok_or("cargo metadata failed")?;
    let json: serde_json::Value = serde_json::from_slice(&out).map_err(|e| e.to_string())?;
    let mut map = BTreeMap::new();
    for pkg in json["packages"].as_array().into_iter().flatten() {
        if pkg["source"].is_null()
            && let (Some(name), Some(manifest)) =
                (pkg["name"].as_str(), pkg["manifest_path"].as_str())
        {
            let dir = Path::new(manifest).parent().unwrap_or(Path::new("/"));
            map.insert(name.to_string(), dir.to_path_buf());
        }
    }
    Ok(map)
}

fn sysroot(workspace: &Path) -> Option<PathBuf> {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let out = std::process::Command::new(rustc)
        .args(["--print", "sysroot"])
        .current_dir(workspace)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    Some(path.canonicalize().unwrap_or(path))
}

/// The unit hash in a target file or folder name: 16 lowercase hex digits after the last `-`
/// that is followed by them and then the end or a `.`.
pub fn unit_hash(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    for (i, _) in name
        .match_indices('-')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        let start = i + 1;
        let end = start + 16;
        if end <= bytes.len()
            && bytes[start..end]
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            && (end == bytes.len() || bytes[end] == b'.')
        {
            return Some(&name[start..end]);
        }
    }
    None
}

/// The package name of a `.fingerprint` or `build` folder name: what is before `-<hash>`.
fn unit_package(name: &str) -> Option<(&str, &str)> {
    let hash = unit_hash(name)?;
    let package = &name[..name.len() - hash.len() - 1];
    Some((package, hash))
}

/// What a file under a profile folder (`debug`, `release`, `<triple>/debug`, ...) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind<'a> {
    /// Not stored: an uplifted copy Cargo makes again from `deps`, a lock, incremental state.
    Skip,
    /// A unit's file, by hash.
    Unit(&'a str),
    /// Anything else Cargo keeps there.
    Other,
}

fn classify(rest: &str) -> Kind<'_> {
    let mut parts = rest.split('/');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    match (first, second) {
        (_, None) => Kind::Skip,
        ("incremental", _) => Kind::Skip,
        (".fingerprint" | "build", Some(dir)) => unit_hash(dir).map_or(Kind::Other, Kind::Unit),
        ("deps", Some(file)) => unit_hash(file).map_or(Kind::Other, Kind::Unit),
        ("examples", Some(file)) => match parts.next() {
            None => unit_hash(file).map_or(Kind::Skip, Kind::Unit),
            Some(_) => Kind::Other,
        },
        _ => Kind::Other,
    }
}

/// Every file and folder under `dir`, as `/`-separated paths below it. Symbolic links are left
/// out (Cargo makes none it needs again), and so are the top-level folders in [`SKIPPED_TOP`].
/// Files with their sizes, and folders, under a target folder.
type Listing = (Vec<(String, u64)>, Vec<String>);

fn walk(dir: &Path) -> Result<Listing, String> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((path, rel)) = stack.pop() {
        let read = std::fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        for entry in read {
            let entry = entry.map_err(|e| format!("{}: {e}", path.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if rel.is_empty() && SKIPPED_TOP.contains(&name.as_str()) {
                continue;
            }
            if name == ".cargo-lock" || name.starts_with(".cargo-") && name.ends_with("lock") {
                continue;
            }
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if kind.is_dir() {
                dirs.push(child.clone());
                stack.push((entry.path(), child));
            } else if kind.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files.push((child, size));
            }
        }
    }
    files.sort();
    dirs.sort();
    Ok((files, dirs))
}

/// The plan for a snapshot of the target folder: which files go in and the unit counts.
struct Plan {
    sources: Vec<Source>,
    dirs: Vec<(String, bool)>,
    workspace_units: usize,
    kept_workspace_units: usize,
}

fn plan(ctx: &Ctx) -> Result<Plan, String> {
    let (files, dirs) = walk(&ctx.target)?;
    // Profile folders: those holding `.fingerprint`.
    let profiles: BTreeSet<String> = dirs
        .iter()
        .filter_map(|d| d.strip_suffix("/.fingerprint").map(str::to_string))
        .chain(
            dirs.iter()
                .filter(|d| d.as_str() == ".fingerprint")
                .map(|_| String::new()),
        )
        .collect();
    let profile_of = |path: &str| -> Option<(String, String)> {
        profiles
            .iter()
            .filter(|p| p.is_empty() || path.starts_with(&format!("{p}/")))
            .max_by_key(|p| p.len())
            .map(|p| {
                let rest = if p.is_empty() {
                    path.to_string()
                } else {
                    path[p.len() + 1..].to_string()
                };
                (p.clone(), rest)
            })
    };

    // Each unit's dep-info files, by profile and hash: `deps/*-<hash>.d`, `build/*-<hash>/*.d`.
    let mut dep_files: BTreeMap<(String, String), Vec<PathBuf>> = BTreeMap::new();
    for (path, _) in &files {
        if !path.ends_with(".d") {
            continue;
        }
        let Some((profile, rest)) = profile_of(path) else {
            continue;
        };
        let mut parts = rest.split('/');
        let hash = match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some("deps"), Some(name), None, _) => unit_hash(name),
            (Some("build"), Some(dir), Some(_), None) => unit_hash(dir),
            _ => None,
        };
        if let Some(hash) = hash {
            dep_files
                .entry((profile, hash.to_string()))
                .or_default()
                .push(ctx.target.join(path));
        }
    }

    // Workspace units per profile, and whether each may be kept.
    let mut units: BTreeMap<(String, String), bool> = BTreeMap::new();
    for dir in &dirs {
        let Some((profile, rest)) = profile_of(dir) else {
            continue;
        };
        let Some(unit_dir) = rest.strip_prefix(".fingerprint/") else {
            continue;
        };
        if unit_dir.contains('/') {
            continue;
        }
        let Some((package, hash)) = unit_package(unit_dir) else {
            continue;
        };
        let Some(package_dir) = ctx.path_packages.get(package) else {
            continue;
        };
        let keep = ctx.tree.as_ref().is_some_and(|tree| {
            unit_keepable(
                ctx,
                tree,
                dep_files
                    .get(&(profile.clone(), hash.to_string()))
                    .map_or(&[][..], Vec::as_slice),
                &ctx.target.join(dir),
                package_dir,
            )
        });
        units.insert((profile, hash.to_string()), keep);
    }

    let unit_of = |path: &str| -> Result<Option<bool>, ()> {
        let Some((profile, rest)) = profile_of(path) else {
            return Ok(None);
        };
        match classify(&rest) {
            Kind::Skip => Err(()),
            Kind::Other => Ok(None),
            Kind::Unit(hash) => Ok(units.get(&(profile, hash.to_string())).copied()),
        }
    };
    let mut sources = Vec::new();
    for (path, size) in files {
        match unit_of(&path) {
            Err(()) | Ok(Some(false)) => {}
            Ok(None) => sources.push(Source {
                path,
                workspace: false,
                size,
            }),
            Ok(Some(true)) => sources.push(Source {
                path,
                workspace: true,
                size,
            }),
        }
    }
    let dirs = dirs
        .into_iter()
        .filter_map(|d| match unit_of(&format!("{d}/x")) {
            Ok(None) => Some((d, false)),
            Ok(Some(true)) => Some((d, true)),
            _ => None,
        })
        .collect();
    Ok(Plan {
        sources,
        dirs,
        workspace_units: units.len(),
        kept_workspace_units: units.values().filter(|k| **k).count(),
    })
}

/// Whether a workspace unit can be kept for its own source tree: Cargo would judge it fresh
/// now, and nothing it read lies outside what the tree's hash covers. That is Cargo's own rule,
/// applied while the snapshot is taken: every input the unit lists (its dep-info files when its
/// fingerprint checks them, its build script's `rerun-if-changed` paths) exists, is a file of the
/// source tree or under an allowed root, and is older than the unit's start (the oldest file in
/// its fingerprint folder; Cargo writes `invoked.timestamp` as the unit starts). A fingerprint
/// this does not understand keeps nothing.
fn unit_keepable(
    ctx: &Ctx,
    tree: &SourceTree,
    dep_files: &[PathBuf],
    fingerprint: &Path,
    package_dir: &Path,
) -> bool {
    let Ok(read) = std::fs::read_dir(fingerprint) else {
        return false;
    };
    let mut start: Option<SystemTime> = None;
    let mut jsons = Vec::new();
    for entry in read.flatten() {
        let Ok(time) = entry.metadata().and_then(|m| m.modified()) else {
            return false;
        };
        start = Some(start.map_or(time, |s| s.min(time)));
        let path = entry.path();
        if path.extension().is_some_and(|x| x == "json") {
            jsons.push(path);
        }
    }
    let Some(start) = start else {
        return false;
    };
    if jsons.is_empty() {
        return false;
    }
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut checks_dep_info = false;
    for path in jsons {
        let Some(json) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return false;
        };
        for local in json["local"].as_array().into_iter().flatten() {
            let Some(kind) = local.as_object().and_then(|o| o.keys().next()) else {
                return false;
            };
            match kind.as_str() {
                "CheckDepInfo" => checks_dep_info = true,
                "RerunIfChanged" => {
                    for p in local["RerunIfChanged"]["paths"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        let Some(p) = p.as_str() else {
                            return false;
                        };
                        inputs.push(package_dir.join(p));
                    }
                }
                // Values Cargo compares itself: a package's file times, an environment variable.
                "Precalculated" | "RerunIfEnvChanged" => {}
                _ => return false,
            }
        }
    }
    if checks_dep_info {
        if dep_files.is_empty() {
            return false;
        }
        for file in dep_files {
            let Ok(text) = std::fs::read_to_string(file) else {
                return false;
            };
            // Cargo runs rustc for a workspace member in the workspace folder, so its paths
            // there are relative to it.
            inputs.extend(
                dep_info_inputs(&text)
                    .into_iter()
                    .map(|p| ctx.workspace.join(p)),
            );
        }
    }
    inputs.iter().all(|input| {
        let input = normalise(input);
        let inside =
            tree.files.contains(&input) || ctx.allowed_roots.iter().any(|r| input.starts_with(r));
        inside
            && std::fs::metadata(&input)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < start)
    })
}

/// The prerequisites a Makefile-style dep-info file names: on each rule line, the paths after
/// the targets (the tokens ending in `:`), with `\ ` read as a space.
pub fn dep_info_inputs(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let mut tokens = Vec::new();
        let mut token = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek().is_some_and(|n| *n == ' ' || *n == '\\') => {
                    token.push(chars.next().unwrap_or(' '));
                }
                ' ' => {
                    if !token.is_empty() {
                        tokens.push(std::mem::take(&mut token));
                    }
                }
                _ => token.push(c),
            }
        }
        if !token.is_empty() {
            tokens.push(token);
        }
        // Everything after the last target (a token ending in `:`) is a prerequisite.
        let Some(last_target) = tokens.iter().rposition(|t| t.ends_with(':')) else {
            continue;
        };
        out.extend(tokens[last_target + 1..].iter().map(PathBuf::from));
    }
    out
}

/// `path` with `.` and `..` resolved by text.
fn normalise(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn nanos_id() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}-{}", std::process::id(), now.as_nanos())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(entry.path()),
                Ok(_) => total += entry.metadata().map(|m| m.len()).unwrap_or(0),
                Err(_) => {}
            }
        }
    }
    total
}

/// What `snapshot` did.
#[derive(Debug)]
pub struct Saved {
    pub key: String,
    pub files: usize,
    pub raw_bytes: u64,
    pub packed_bytes: u64,
    pub workspace_units: usize,
    pub kept_workspace_units: usize,
    /// False when a restore was reading the older snapshot of this key, which was kept.
    pub installed: bool,
    pub pruned: Vec<String>,
}

/// Saves the target folder under the current key, then prunes.
pub fn snapshot(ctx: &Ctx) -> Result<Saved, String> {
    if !ctx.target.is_dir() {
        return Err(format!(
            "no target folder at {}: build first",
            ctx.target.display()
        ));
    }
    let marker = ctx.target.join(target_guard::MARKER);
    if let Ok(other) = std::fs::read_to_string(&marker)
        && other.trim() != ctx.workspace.to_string_lossy()
    {
        return Err(format!(
            "the target folder {} was last built by the checkout at {}, not this one: its \
             workspace crates may not match this checkout (NETC-27). Snapshot from that \
             checkout, or clean the target folder first.",
            ctx.target.display(),
            other.trim()
        ));
    }
    let plan = plan(ctx)?;
    let raw_bytes: u64 = plan.sources.iter().map(|s| s.size).sum();
    let snapshots = ctx.snapshots();
    std::fs::create_dir_all(&snapshots).map_err(|e| format!("{}: {e}", snapshots.display()))?;
    let id = nanos_id();
    let tmp = snapshots.join(format!(".tmp-{id}"));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let result = (|| {
        let files = archive::write(&ctx.target, &plan.sources, &tmp, ctx.threads)?;
        let packed_bytes = files
            .iter()
            .map(|e| e.frames.iter().map(|f| u64::from(*f)).sum::<u64>())
            .sum();
        if packed_bytes > ctx.limits.max_bytes {
            return Err(format!(
                "the snapshot takes {} but build.snapshot_max_gib allows {}: not saved",
                gib(packed_bytes),
                gib(ctx.limits.max_bytes)
            ));
        }
        let index = Index {
            format: key::FORMAT,
            id: id.clone(),
            key: ctx.key(),
            created_secs: now_secs(),
            workspace: ctx.workspace.to_string_lossy().into_owned(),
            tree: ctx.tree.as_ref().map(|t| t.hash.clone()),
            dirs: plan.dirs.clone(),
            files,
            raw_bytes,
            packed_bytes,
            workspace_units: plan.workspace_units,
            kept_workspace_units: plan.kept_workspace_units,
        };
        write_file(&tmp.join("key.txt"), ctx.key_text.as_bytes())?;
        write_file(&tmp.join("lock"), id.as_bytes())?;
        write_file(&tmp.join("last_used"), now_secs().to_string().as_bytes())?;
        let json = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
        // The index last: a folder without one is never read.
        write_file(&tmp.join("index.json"), &json)?;
        Ok(index)
    })();
    let index = match result {
        Ok(index) => index,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(err);
        }
    };
    let installed = install(&snapshots, &ctx.key(), &tmp)?;
    let pruned = prune(&ctx.cache, ctx.limits)?;
    Ok(Saved {
        key: index.key,
        files: index.files.len(),
        raw_bytes,
        packed_bytes: index.packed_bytes,
        workspace_units: index.workspace_units,
        kept_workspace_units: index.kept_workspace_units,
        installed,
        pruned,
    })
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Renames `tmp` to `<snapshots>/<key>`, replacing an older snapshot of the key unless a restore
/// holds it.
fn install(snapshots: &Path, key: &str, tmp: &Path) -> Result<bool, String> {
    let fin = snapshots.join(key);
    if fin.exists() {
        let lock = File::open(fin.join("lock")).ok();
        if let Some(lock) = &lock
            && lock.try_lock().is_err()
        {
            let _ = std::fs::remove_dir_all(tmp);
            return Ok(false);
        }
        let trash = snapshots.join(format!(".trash-{}", nanos_id()));
        std::fs::rename(&fin, &trash).map_err(|e| format!("{}: {e}", fin.display()))?;
        drop(lock);
        let _ = std::fs::remove_dir_all(&trash);
    }
    match std::fs::rename(tmp, &fin) {
        Ok(()) => Ok(true),
        Err(_) if fin.exists() => {
            // Another snapshot of the same key won the race: keep it.
            let _ = std::fs::remove_dir_all(tmp);
            Ok(false)
        }
        Err(e) => Err(format!("{}: {e}", fin.display())),
    }
}

/// One snapshot in the cache folder.
#[derive(Clone, Debug)]
pub struct Listed {
    pub key: String,
    pub dir: PathBuf,
    pub bytes: u64,
    pub created_secs: u64,
    pub last_used_secs: u64,
}

/// The snapshots in the cache folder, most recently used first.
pub fn list(cache: &Path) -> Vec<Listed> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(cache.join("snapshots"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !entry.path().join("index.json").is_file() {
            continue;
        }
        let dir = entry.path();
        let read_secs = |file: &str| {
            std::fs::read_to_string(dir.join(file))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
        };
        let created = std::fs::metadata(dir.join("index.json"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(Listed {
            key: name,
            bytes: dir_size(&dir),
            created_secs: created,
            last_used_secs: read_secs("last_used").unwrap_or(created),
            dir,
        });
    }
    out.sort_by(|a, b| {
        (b.last_used_secs, b.created_secs, &b.key).cmp(&(a.last_used_secs, a.created_secs, &a.key))
    });
    out
}

/// Removes the least recently used snapshots until at most `limits.keep` remain within
/// `limits.max_bytes`, skipping any a restore holds; also clears what a crashed run left.
/// Returns the keys removed.
pub fn prune(cache: &Path, limits: Limits) -> Result<Vec<String>, String> {
    let snapshots = cache.join("snapshots");
    // Leftovers: trash always, a temporary folder a day old.
    for entry in std::fs::read_dir(&snapshots)
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 24 * 3600);
        if name.starts_with(".trash-") || (name.starts_with(".tmp-") && old) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let mut kept = 0usize;
    let mut bytes = 0u64;
    let mut removed = Vec::new();
    for snap in list(cache) {
        if kept < limits.keep && bytes + snap.bytes <= limits.max_bytes {
            kept += 1;
            bytes += snap.bytes;
            continue;
        }
        let lock = File::open(snap.dir.join("lock")).ok();
        if let Some(lock) = &lock
            && lock.try_lock().is_err()
        {
            continue;
        }
        let trash = snapshots.join(format!(".trash-{}", nanos_id()));
        if std::fs::rename(&snap.dir, &trash).is_ok() {
            drop(lock);
            let _ = std::fs::remove_dir_all(&trash);
            removed.push(snap.key);
        }
    }
    Ok(removed)
}

/// What `restore` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Restored {
    Hit {
        key: String,
        files: usize,
        bytes: u64,
        /// Workspace units kept (same folder and source tree), or `None` when all were left out,
        /// with the reason.
        workspace: Result<usize, &'static str>,
    },
    Miss {
        key: String,
        /// The nearest snapshot's key and the key lines that differ (ours, theirs).
        nearest: Option<(String, Vec<String>, Vec<String>)>,
    },
}

/// Restores the snapshot for the current key into the target folder. The target folder must be
/// missing or empty unless `replace`, which moves it aside first.
pub fn restore(ctx: &Ctx, replace: bool) -> Result<Restored, String> {
    let key = ctx.key();
    let dir = ctx.snapshots().join(&key);
    if !dir.join("index.json").is_file() {
        let nearest = list(&ctx.cache).into_iter().find_map(|s| {
            let theirs = std::fs::read_to_string(s.dir.join("key.txt")).ok()?;
            let (ours, theirs) = key::differing_lines(&ctx.key_text, &theirs);
            Some((s.key, ours, theirs))
        });
        return Ok(Restored::Miss { key, nearest });
    }
    if !replace && ctx.target.exists() && !is_empty_dir(&ctx.target) {
        return Err(format!(
            "the target folder {} is not empty: remove it first, or pass --replace",
            ctx.target.display()
        ));
    }
    // Hold the snapshot against prune and replacement while reading it, and check the index is
    // the one locked.
    let lock = File::open(dir.join("lock")).map_err(|e| format!("{}: {e}", dir.display()))?;
    lock.lock_shared()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let locked_id = std::fs::read_to_string(dir.join("lock")).unwrap_or_default();
    let text = std::fs::read(dir.join("index.json"))
        .map_err(|e| format!("snapshot {key} was removed while restoring: {e}"))?;
    let index: Index = serde_json::from_slice(&text).map_err(|e| format!("snapshot {key}: {e}"))?;
    if index.id != locked_id.trim() || index.key != key || index.format != key::FORMAT {
        return Err(format!(
            "snapshot {key} was replaced while restoring; run restore again"
        ));
    }

    let start = SystemTime::now();
    let keep_workspace: Result<(), &'static str> =
        if index.workspace != ctx.workspace.to_string_lossy() {
            Err("another checkout folder")
        } else {
            match (&ctx.tree, &index.tree) {
                (Some(tree), Some(theirs)) if tree.hash == *theirs && tree.newest < start => Ok(()),
                (Some(_), Some(_)) => Err("another source tree"),
                _ => Err("not a git checkout"),
            }
        };
    let parent = ctx
        .target
        .parent()
        .ok_or("the target folder has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let name = ctx
        .target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "target".into());
    let tmp = parent.join(format!(".{name}-restore-{}", nanos_id()));
    let result = (|| {
        std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for (d, ws) in &index.dirs {
            if !*ws || keep_workspace.is_ok() {
                let path = tmp.join(d);
                std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        let entries: Vec<&Entry> = index
            .files
            .iter()
            .filter(|e| !e.workspace || keep_workspace.is_ok())
            .collect();
        let time_of = |e: &Entry| if e.workspace { start } else { e.modified() };
        archive::read(&dir, &entries, &tmp, &time_of, ctx.threads)?;
        target_guard::claim(&tmp, &ctx.workspace)?;
        Ok::<_, String>((entries.len(), entries.iter().map(|e| e.size).sum::<u64>()))
    })();
    drop(lock);
    let (files, bytes) = match result {
        Ok(done) => done,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(err);
        }
    };
    // Into place: a missing or empty target is replaced by rename; a full one is moved aside.
    let mut aside = None;
    if ctx.target.exists() {
        if is_empty_dir(&ctx.target) {
            let _ = std::fs::remove_dir(&ctx.target);
        } else if replace {
            let old = parent.join(format!(".{name}-old-{}", nanos_id()));
            if let Err(e) = std::fs::rename(&ctx.target, &old) {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(format!("{}: {e}", ctx.target.display()));
            }
            aside = Some(old);
        }
    }
    if let Err(e) = std::fs::rename(&tmp, &ctx.target) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!(
            "{}: {e}: another restore or build filled it first",
            ctx.target.display()
        ));
    }
    if let Some(old) = aside {
        let _ = std::fs::remove_dir_all(old);
    }
    let _ = std::fs::write(dir.join("last_used"), now_secs().to_string());
    Ok(Restored::Hit {
        key,
        files,
        bytes,
        workspace: keep_workspace.map(|()| index.kept_workspace_units),
    })
}

fn absolute(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

fn is_empty_dir(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut r| r.next().is_none())
}

pub fn gib(bytes: u64) -> String {
    format!("{:.2} GiB", bytes as f64 / f64::from(1u32 << 30))
}

/// Whether sccache is on `PATH`, with its version line.
pub fn sccache_version() -> Option<String> {
    std::process::Command::new("sccache")
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The shell lines that put sccache in front of rustc, with its cache in the cache folder.
pub fn sccache_env(cache: &Path, max_gib: u32) -> String {
    format!(
        "export RUSTC_WRAPPER=sccache\nexport SCCACHE_DIR={}\nexport SCCACHE_CACHE_SIZE={}G\n",
        shell_quote(&cache.join("sccache").to_string_lossy()),
        max_gib.max(1)
    )
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+:@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

pub const SCCACHE_MISSING: &str = "sccache is not installed, so there is no shared compile \
cache: builds still work, each checkout compiling its own crates. To add it: `cargo install \
sccache --locked` (or your package manager's sccache), then `eval \"$(cargo run -q -p xtask -- \
cache env)\"`. xtask ci never needs it.";

/// Runs `xtask cache <args>`.
pub fn run(workspace: &Path, args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter();
    let command = args.next().unwrap_or_default();
    let mut target = None;
    let mut replace = false;
    let mut require = false;
    let mut keep = None;
    let mut max_gib = None;
    let mut workspace = workspace.to_path_buf();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" => {
                workspace = absolute(PathBuf::from(
                    args.next().ok_or("--workspace needs a folder")?,
                ))
            }
            "--target-dir" => {
                target = Some(PathBuf::from(
                    args.next().ok_or("--target-dir needs a folder")?,
                ))
            }
            "--replace" => replace = true,
            "--require" => require = true,
            "--keep" => {
                keep = Some(
                    args.next()
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or("--keep needs a number")?,
                )
            }
            "--max-gib" => {
                max_gib = Some(
                    args.next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .ok_or("--max-gib needs a number")?,
                )
            }
            other => return Err(format!("cache: unknown argument {other}\nusage: {USAGE}")),
        }
    }
    let target = target.map(absolute);
    let workspace = workspace.as_path();
    match command.as_str() {
        "snapshot" => {
            let ctx = Ctx::gather(workspace, target)?;
            let started = Instant::now();
            let saved = snapshot(&ctx)?;
            println!(
                "snapshot {} {}: {} files, {} in the target folder, {} stored, {} of {} \
                 workspace units reusable in this checkout, in {:.1} s",
                saved.key,
                if saved.installed {
                    "saved"
                } else {
                    "not saved (a restore is reading the older one)"
                },
                saved.files,
                gib(saved.raw_bytes),
                gib(saved.packed_bytes),
                saved.kept_workspace_units,
                saved.workspace_units,
                started.elapsed().as_secs_f64()
            );
            for key in saved.pruned {
                println!("pruned snapshot {key}");
            }
            Ok(())
        }
        "restore" => {
            let ctx = Ctx::gather(workspace, target)?;
            let started = Instant::now();
            match restore(&ctx, replace)? {
                Restored::Hit {
                    key,
                    files,
                    bytes,
                    workspace,
                } => {
                    println!(
                        "cache hit {key}: restored {files} files ({}) into {} in {:.1} s",
                        gib(bytes),
                        ctx.target.display(),
                        started.elapsed().as_secs_f64()
                    );
                    match workspace {
                        Ok(n) => println!(
                            "workspace crates: {n} units kept (same folder and source tree)"
                        ),
                        Err(why) => {
                            println!("workspace crates: left out ({why}); Cargo builds them")
                        }
                    }
                    Ok(())
                }
                Restored::Miss { key, nearest } => {
                    println!(
                        "cache miss: no snapshot for key {key} in {}",
                        ctx.cache.display()
                    );
                    if let Some((theirs_key, ours, theirs)) = nearest {
                        println!("the most recently used snapshot, {theirs_key}, differs in:");
                        for line in ours {
                            println!("  this checkout: {line}");
                        }
                        for line in theirs {
                            println!("  snapshot:      {line}");
                        }
                    }
                    if require {
                        std::process::exit(3);
                    }
                    Ok(())
                }
            }
        }
        "prune" => {
            let cache = cache_root().ok_or("no cache folder: set EUC_CACHE_DIR")?;
            let settings = euc_build::BuildSettings::load(&workspace.join(".."));
            let mut limits = Limits::from_settings(&settings);
            if let Some(keep) = keep {
                limits.keep = keep;
            }
            if let Some(gib) = max_gib {
                limits.max_bytes = gib << 30;
            }
            let removed = prune(&cache, limits)?;
            println!(
                "prune: removed {} snapshots; keeping at most {} within {}",
                removed.len(),
                limits.keep,
                gib(limits.max_bytes)
            );
            for key in removed {
                println!("  {key}");
            }
            Ok(())
        }
        "status" => {
            let ctx = Ctx::gather(workspace, target)?;
            let key = ctx.key();
            println!("cache folder: {}", ctx.cache.display());
            println!("target folder: {}", ctx.target.display());
            println!("key: {key}");
            let snaps = list(&ctx.cache);
            let total: u64 = snaps.iter().map(|s| s.bytes).sum();
            println!(
                "snapshots: {} ({}), limits {} snapshots and {}",
                snaps.len(),
                gib(total),
                ctx.limits.keep,
                gib(ctx.limits.max_bytes)
            );
            for s in &snaps {
                println!(
                    "  {}{} {} used {} s ago",
                    s.key,
                    if s.key == key { " (this key)" } else { "" },
                    gib(s.bytes),
                    now_secs().saturating_sub(s.last_used_secs)
                );
            }
            match sccache_version() {
                Some(v) => {
                    let wrapper = std::env::var("RUSTC_WRAPPER").unwrap_or_default();
                    println!(
                        "sccache: {v}; RUSTC_WRAPPER={}",
                        if wrapper.is_empty() {
                            "(not set: off)"
                        } else {
                            &wrapper
                        }
                    );
                    if let Ok(out) = std::process::Command::new("sccache")
                        .arg("--show-stats")
                        .output()
                    {
                        print!("{}", String::from_utf8_lossy(&out.stdout));
                    }
                }
                None => println!("sccache: not installed. {SCCACHE_MISSING}"),
            }
            Ok(())
        }
        "env" => {
            let cache = cache_root().ok_or("no cache folder: set EUC_CACHE_DIR")?;
            let settings = euc_build::BuildSettings::load(&workspace.join(".."));
            if sccache_version().is_none() {
                return Err(SCCACHE_MISSING.into());
            }
            print!("{}", sccache_env(&cache, settings.sccache_max_gib));
            Ok(())
        }
        _ => Err(format!("usage: {USAGE}")),
    }
}

#[cfg(test)]
mod tests;
