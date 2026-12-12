//! Starter templates with code (MCP-18): a game-shaped crate in a repository of its own, read at
//! one commit and copied into a new game with the game's names.
//!
//! A template's `source` in `new-game.ron` names the starter's repository, its commit and the
//! engine commit that commit pins. The starter is fetched by commit into a cache under the
//! engine root, `.eucalyptus/templates/<id>.git`, only when the commit is not there yet, so a
//! starter used once works offline. Its names are placeholders that are valid where they stand,
//! so the starter builds in its own repository ([`template_placeholders`]).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::plan::{plugin_name, Plan};
use super::repository::{check_commit, check_git_url, run_git, EngineRef};
use super::{NewGame, NewGameError};

/// Where fetched starters are kept, relative to the engine root: one bare repository per
/// template id. Everything in it is read by full commit id.
pub const TEMPLATE_CACHE: &str = ".eucalyptus/templates";

/// How long one fetch of a starter may take before it is stopped.
const FETCH_TIMEOUT: Duration = Duration::from_secs(120);

/// The starter files a game gets: its manifest and these folders. The starter's README,
/// licence, scripts, toolchain, `.cargo/`, `.gitignore` and lock are its own.
const COPIED_FILES: &[&str] = &["Cargo.toml"];
const COPIED_FOLDERS: &[&str] = &["src/", "tests/", "examples/", "content/"];

/// The game name placeholder, as the Rust string literal it is replaced as.
const NAME_LITERAL: &str = "\"Template Game Name\"";

/// What the scaffold replaces in template `id`'s files, longest first, each with its
/// replacement for `plan`. Each is valid where it stands, so the template builds in place:
/// - `TEMPLATE_<ID>` (upper case): `plan.crate_name` upper case (the content variable);
/// - `plugin_name("template-<id>")`, e.g. `Template2dTopDownPlugin`: `plan.plugin`;
/// - `template_<id>`, the template's package name, so `-p template_<id>` builds it:
///   `plan.crate_name`;
/// - `template-<id>` (underscores as hyphens), its program: `plan.slug`;
/// - `"Template Game Name"`, only as a whole Rust string literal, quotes included: `plan.name`
///   written as a Rust string literal (`{:?}`), so a name with `"` or `\` stays valid.
pub fn template_placeholders(id: &str, plan: &Plan) -> [(String, String); 5] {
    placeholders(id, &GameNames::of(plan))
}

/// A game's names, as a [`Plan`] or a `game.ron` gives them.
pub(crate) struct GameNames<'a> {
    pub name: &'a str,
    pub slug: &'a str,
    pub crate_name: &'a str,
    pub plugin: String,
}

impl<'a> GameNames<'a> {
    pub(crate) fn of(plan: &'a Plan) -> Self {
        Self {
            name: &plan.name,
            slug: &plan.slug,
            crate_name: &plan.crate_name,
            plugin: plan.plugin.clone(),
        }
    }
}

fn placeholders(id: &str, game: &GameNames<'_>) -> [(String, String); 5] {
    let package = format!("template_{id}");
    let program = package.replace('_', "-");
    let mut out = [
        (package.to_uppercase(), game.crate_name.to_uppercase()),
        (plugin_name(&program), game.plugin.clone()),
        (package, game.crate_name.to_string()),
        (program, game.slug.to_string()),
        (NAME_LITERAL.to_string(), format!("{:?}", game.name)),
    ];
    out.sort_by_key(|(placeholder, _)| std::cmp::Reverse(placeholder.len()));
    out
}

/// `text` with every placeholder of template `id` replaced. Each placeholder is replaced in
/// one pass over the original text, so a replacement is never read again as a placeholder.
pub fn fill_template(text: &str, id: &str, plan: &Plan) -> String {
    fill_names(text, id, &GameNames::of(plan))
}

pub(crate) fn fill_names(text: &str, id: &str, game: &GameNames<'_>) -> String {
    let placeholders = placeholders(id, game);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'scan: while !rest.is_empty() {
        for (placeholder, value) in &placeholders {
            if let Some(after) = rest.strip_prefix(placeholder.as_str()) {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        let next = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..next]);
        rest = &rest[next..];
    }
    out
}

/// `lock` with the `[[package]]` entry of `crate_name` (the root package, with no `source`) moved
/// to where Cargo sorts it by name. The game's name replaces the starter's in place, so without
/// this the first build re-sorts the lock and the game starts with a changed `Cargo.lock`.
pub(crate) fn sort_root_package(lock: &str, crate_name: &str) -> String {
    const ENTRY: &str = "[[package]]\n";
    let Some(first) = lock.find(ENTRY) else {
        return lock.to_string();
    };
    let (head, body) = lock.split_at(first);
    // Entries are separated by one blank line; the last one ends the file.
    let tail = &body[body.trim_end_matches('\n').len()..];
    let mut entries: Vec<&str> = body
        .trim_end_matches('\n')
        .split("\n\n[[package]]\n")
        .collect();
    entries[0] = &entries[0][ENTRY.len()..];
    let name = |entry: &str| {
        entry
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("name = \""))
            .and_then(|line| line.strip_suffix('"'))
            .unwrap_or_default()
            .to_string()
    };
    let Some(at) = entries
        .iter()
        .position(|entry| name(entry) == crate_name && !entry.contains("\nsource = "))
    else {
        return lock.to_string();
    };
    let root = entries.remove(at);
    let to = entries
        .iter()
        .position(|entry| name(entry).as_str() > crate_name)
        .unwrap_or(entries.len());
    entries.insert(to, root);
    let entries: Vec<String> = entries
        .iter()
        .map(|entry| format!("{ENTRY}{entry}"))
        .collect();
    format!("{head}{}{tail}", entries.join("\n\n"))
}

/// The starter a game is made from: a repository and one commit in it. `game.ron` keeps it as
/// `template_source`, so a game can say which starter it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterRef {
    pub git: String,
    /// A full 40-character commit id.
    pub rev: String,
}

impl StarterRef {
    /// `rev` of the starter at `git`. Refuses anything but a full commit id, and any URL but an
    /// `https` one with no credential or port; `file://` too when `allow_file`, as the
    /// `template_git` override allows it.
    pub fn new(git: &str, rev: &str, allow_file: bool) -> Result<Self, NewGameError> {
        if !full_commit(rev) {
            return Err(NewGameError::Engine(format!(
                "template_rev `{rev}` is not a full commit id: give the 40 lower-case hex digits"
            )));
        }
        check_starter_url(git, allow_file)
            .map_err(|why| NewGameError::Engine(format!("template_git {why}")))?;
        Ok(Self {
            git: git.to_string(),
            rev: rev.to_string(),
        })
    }
}

/// Whether `rev` is a full commit id.
pub(crate) fn full_commit(rev: &str) -> bool {
    rev.len() == 40 && rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Why `git` is not a URL a starter may be read from, or `Ok`: MCP-17's checks, then `https`
/// only (or `file://` when `allow_file`), with no user name or port.
pub(crate) fn check_starter_url(git: &str, allow_file: bool) -> Result<(), String> {
    check_git_url(git)?;
    let (scheme, rest) = git.split_once("://").unwrap_or_default();
    let scheme = scheme.to_ascii_lowercase();
    let allowed = scheme == "https" || (allow_file && scheme == "file");
    if !allowed {
        return Err(if allow_file {
            format!("has the scheme `{scheme}`; a starter is read over https or from file://")
        } else {
            format!("has the scheme `{scheme}`; a starter is read over https")
        });
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.contains('@') {
        return Err(
            "may not name a user: give git a credential through its own configuration".into(),
        );
    }
    if authority.contains(':') {
        return Err("may not name a port".into());
    }
    Ok(())
}

/// The starter a game from template `template` is made from, with the engine commit
/// `new-game.ron` records for it when the overrides leave its commit alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starter {
    pub template: String,
    pub source: StarterRef,
    /// The engine commit the starter pins, as `new-game.ron` records it. `None` when
    /// `template_rev` names another commit: the starter's own manifest says then.
    pub engine: Option<String>,
}

/// A starter's files at its commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterFiles {
    /// What a game gets, by path relative to the starter's root, sorted: the text files, whose
    /// names the scaffold replaces.
    pub files: Vec<(String, String)>,
    /// What a game gets that is not text (a font, an image, a sound), by path, sorted. Written
    /// as it is: no names are replaced in it.
    pub binary: Vec<(String, Vec<u8>)>,
    /// The starter's `Cargo.lock`, which its checks ran with.
    pub lock: Option<String>,
    /// The engine commit every engine line of its manifest pins.
    pub engine: String,
}

impl NewGame {
    /// The starter a game from `template_id` is made from: the template's `source`, with
    /// [`NewGame::template_git`] and [`NewGame::template_rev`] in place of its URL and commit
    /// when they are set. `None` for a template with no repository. Nothing is fetched.
    pub fn starter(&self, template_id: &str) -> Result<Option<Starter>, NewGameError> {
        let source = self
            .data
            .template(template_id)
            .and_then(|template| template.source.as_ref());
        let Some(source) = source else {
            if self.template_git.is_some() || self.template_rev.is_some() {
                return Err(NewGameError::Engine(format!(
                    "template_git and template_rev name a starter's repository, and the {template_id} template has none"
                )));
            }
            return Ok(None);
        };
        let git = self.template_git.as_deref().unwrap_or(&source.git);
        let rev = self.template_rev.as_deref().unwrap_or(&source.rev);
        let source_ref = StarterRef::new(git, rev, self.template_git.is_some())?;
        Ok(Some(Starter {
            template: template_id.to_string(),
            engine: (rev == source.rev).then(|| source.engine.clone()),
            source: source_ref,
        }))
    }

    /// The bare repository `starter` is fetched into.
    pub fn starter_cache(&self, starter: &Starter) -> PathBuf {
        self.root
            .join(TEMPLATE_CACHE)
            .join(format!("{}.git", starter.template))
    }

    /// Whether `starter`'s commit is in the cache, so making a game needs no network.
    pub fn starter_cached(&self, starter: &Starter) -> bool {
        has_commit(&self.starter_cache(starter), &starter.source.rev)
    }

    /// The engine commit `starter` pins, without the network: as recorded, or from the cache.
    pub fn starter_engine(&self, starter: &Starter) -> Option<String> {
        starter.engine.clone().or_else(|| {
            let cache = self.starter_cache(starter);
            let manifest = show_file(&cache, &starter.source.rev, "Cargo.toml")?;
            pinned_engine(&manifest).ok()
        })
    }

    /// `starter`'s files, fetched into the cache first when its commit is not there. Refuses a
    /// starter whose manifest pins another engine commit than `new-game.ron` records.
    pub fn starter_files(&self, starter: &Starter) -> Result<StarterFiles, NewGameError> {
        let cache = self.starter_cache(starter);
        fetch(&cache, &starter.source)?;
        let rev = &starter.source.rev;
        let listed = list_tree(&cache, rev).unwrap_or_default();
        // A path is joined to the game's folder and written, so one that could leave it, or
        // write into a repository's own `.git`, refuses the whole starter before anything is
        // written. Git's own checks (`transfer.fsckObjects` on fetch) refuse such a tree too;
        // this holds for a cache filled some other way.
        if let Some(path) = listed.iter().find(|path| !safe_starter_path(path)) {
            return Err(NewGameError::Engine(format!(
                "the {} starter at {rev} lists the path {path:?}, which could write outside the game's folder; it is refused and nothing was written",
                starter.template
            )));
        }
        let mut files = Vec::new();
        let mut binary = Vec::new();
        for path in listed.iter().map(String::as_str) {
            let copied = COPIED_FILES.contains(&path)
                || COPIED_FOLDERS.iter().any(|folder| path.starts_with(folder));
            if !copied {
                continue;
            }
            let bytes = show_bytes(&cache, rev, path).ok_or_else(|| {
                NewGameError::Engine(format!(
                    "{path} in the {} starter at {rev} does not read",
                    starter.template
                ))
            })?;
            match String::from_utf8(bytes) {
                Ok(text) => files.push((path.to_string(), text)),
                // The manifest is read as text below, so a manifest that is not text fails there.
                Err(err) => binary.push((path.to_string(), err.into_bytes())),
            }
        }
        let manifest = files
            .iter()
            .find(|(path, _)| path == "Cargo.toml")
            .map(|(_, text)| text.clone())
            .ok_or_else(|| {
                NewGameError::Engine(format!(
                    "the {} starter at {} commit {rev} has no Cargo.toml",
                    starter.template, starter.source.git
                ))
            })?;
        let engine = pinned_engine(&manifest).map_err(|why| {
            NewGameError::Engine(format!("the {} starter at {rev}: {why}", starter.template))
        })?;
        if let Some(recorded) = &starter.engine
            && *recorded != engine
        {
            return Err(NewGameError::Engine(format!(
                "{} records engine commit {recorded} for the {} starter at {rev}, but its Cargo.toml pins {engine}: fix the template's source",
                super::DATA_FILE,
                starter.template
            )));
        }
        files.sort();
        binary.sort();
        Ok(StarterFiles {
            files,
            binary,
            lock: show_file(&cache, rev, "Cargo.lock"),
            engine,
        })
    }

    /// Whether a game from `starter`, which pins engine commit `pinned`, may build against
    /// `engine`. The same commit is fine. One that descends from `pinned` is allowed with the
    /// warning returned, since the starter was tested only at `pinned`. Any other is refused:
    /// the starter may use engine API it lacks. Both must be in the engine checkout.
    pub fn check_starter_engine(
        &self,
        starter: &Starter,
        pinned: &str,
        engine: &EngineRef,
    ) -> Result<Option<String>, NewGameError> {
        if engine.rev == pinned {
            return Ok(None);
        }
        check_commit(&self.root, pinned)?;
        check_commit(&self.root, &engine.rev)?;
        let descends = Command::new("git")
            .args(["merge-base", "--is-ancestor", pinned, &engine.rev])
            .current_dir(&self.root)
            .status()
            .is_ok_and(|status| status.success());
        if !descends {
            return Err(NewGameError::Engine(format!(
                "engine commit {} does not descend from {pinned}, the commit the {} starter at {} pins, so the starter may use engine code it lacks. Leave engine_rev out to build against {pinned}, or name a commit that descends from it",
                engine.rev, starter.template, starter.source.rev
            )));
        }
        Ok(Some(newer_engine_warning(starter, pinned, &engine.rev)))
    }
}

/// The warning for a game whose engine is newer than its starter's.
pub(crate) fn newer_engine_warning(starter: &Starter, pinned: &str, engine: &str) -> String {
    format!(
        "The {} starter at {} was tested only at engine commit {pinned}, and this game builds against {engine}. Build and test the game before working on it; `xtask starter-check` tests a starter against newer engine commits.",
        starter.template, starter.source.rev
    )
}

/// The engine commit every engine line of a starter's `[workspace.dependencies]` pins.
fn pinned_engine(manifest: &str) -> Result<String, String> {
    let mut revs: Vec<String> = Vec::new();
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.dependencies]";
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if !inside || !name.trim().starts_with("euc_") {
            continue;
        }
        let rev = value
            .split_once("rev")
            .and_then(|(_, rest)| rest.split('"').nth(1))
            .ok_or_else(|| format!("{} is not pinned by rev", name.trim()))?;
        if !revs.iter().any(|known| known == rev) {
            revs.push(rev.to_string());
        }
    }
    match revs.as_slice() {
        [rev] if full_commit(rev) => Ok(rev.clone()),
        [rev] => Err(format!(
            "its engine lines pin `{rev}`, not a full commit id"
        )),
        [] => Err("its Cargo.toml pins no engine crate in [workspace.dependencies]".into()),
        _ => Err(format!(
            "its engine lines pin different commits: {}",
            revs.join(", ")
        )),
    }
}

/// Whether the repository at `dir` has commit `rev`.
fn has_commit(dir: &Path, rev: &str) -> bool {
    dir.is_dir() && run_git(dir, &["cat-file", "-e", &format!("{rev}^{{commit}}")]).is_some()
}

/// Every file path in commit `rev` of the repository at `dir`, as stored: `ls-tree -z`, so a
/// name with a quote, a newline or a byte past ASCII comes back as it is, not quoted. `None`
/// when git fails or a name is not UTF-8.
fn list_tree(dir: &Path, rev: &str) -> Option<Vec<String>> {
    let output = Command::new("git")
        .args(["ls-tree", "-r", "-z", "--name-only", rev])
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8(name.to_vec()).ok())
        .collect()
}

/// Whether a starter's file `path` stays inside the folder it is joined to: relative, with no
/// backslash or drive colon (which another platform reads as a separator or a root), and every
/// component one [`safe_component`] allows.
pub(crate) fn safe_starter_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && path.split('/').all(safe_component)
}

/// A path component that names neither its folder, its parent nor a `.git`, on any file
/// system git knows: not empty, `.` or `..`; not ending in a dot or a space, which Windows
/// drops (`.git.`, `.git `); not `.git` in any case, nor with the code points HFS+ ignores
/// between its letters; not `git~1`, the 8.3 short name NTFS gives `.git`.
fn safe_component(part: &str) -> bool {
    /// The code points HFS+ ignores when it compares names (git's `is_hfs_dotgit`).
    fn hfs_ignored(c: char) -> bool {
        matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
    }
    let folded: String = part.chars().filter(|c| !hfs_ignored(*c)).collect();
    !part.is_empty()
        && part != "."
        && part != ".."
        && !part.ends_with(['.', ' '])
        && !folded.eq_ignore_ascii_case(".git")
        && !part.eq_ignore_ascii_case("git~1")
}

/// `path` at `rev` in the repository at `dir`, when it is there and is text.
fn show_file(dir: &Path, rev: &str, path: &str) -> Option<String> {
    String::from_utf8(show_bytes(dir, rev, path)?).ok()
}

/// `path` at `rev` in the repository at `dir`, as stored, when it is there.
fn show_bytes(dir: &Path, rev: &str, path: &str) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .args(["show", &format!("{rev}:{path}")])
        .current_dir(dir)
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// Fetches `starter`'s commit into the bare repository `cache` when it is not there. Git runs
/// with no prompt and a timeout, so a missing credential fails rather than waits; its own
/// credential helpers apply. One retry when another call holds the cache's lock.
fn fetch(cache: &Path, starter: &StarterRef) -> Result<(), NewGameError> {
    if has_commit(cache, &starter.rev) {
        return Ok(());
    }
    fs::create_dir_all(cache).map_err(|err| NewGameError::io(cache, err))?;
    if !cache.join("HEAD").is_file() {
        run_git(cache, &["init", "--bare", "--quiet"]).ok_or_else(|| {
            NewGameError::Engine(format!("git init in {} failed", cache.display()))
        })?;
    }
    let mut result = fetch_once(cache, starter);
    if result.as_ref().is_err_and(|why| why.contains(".lock")) {
        result = fetch_once(cache, starter);
    }
    let failed = |why: String| {
        NewGameError::Engine(format!(
            "the starter commit {} is not cached and could not be fetched from {}: {why}. A private repository needs a credential from git's own configuration (`gh auth setup-git`, Git Credential Manager or a credential helper)",
            starter.rev, starter.git
        ))
    };
    result.map_err(failed)?;
    if !has_commit(cache, &starter.rev) {
        return Err(failed("the fetch did not bring that commit".into()));
    }
    Ok(())
}

/// One checked `git fetch --depth 1 <git> <rev>` into `cache`, stopped after [`FETCH_TIMEOUT`].
fn fetch_once(cache: &Path, starter: &StarterRef) -> Result<(), String> {
    let mut child = Command::new("git")
        .args([
            // Git's object checks, which refuse a tree entry named `..` or `.git`.
            "-c",
            "transfer.fsckObjects=true",
            "fetch",
            "--quiet",
            "--no-tags",
            "--depth",
            "1",
            &starter.git,
            &starter.rev,
        ])
        .current_dir(cache)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("git did not start: {err}"))?;
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if waited >= FETCH_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("git took more than {}s", FETCH_TIMEOUT.as_secs()));
            }
            Ok(None) => {
                std::thread::sleep(step);
                waited += step;
            }
            Err(err) => return Err(format!("git: {err}")),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("git: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// A starter's manifest as a game's crate manifest: without the tables that make it a workspace
/// (`[workspace]` and its sub-tables, `[patch]` and `[profile]`), with the engine crates whose
/// starter workspace line leaves default features out, and the features each line lists.
pub(crate) struct StarterManifest {
    pub text: String,
    pub lean: Vec<String>,
    pub features: Vec<(String, String)>,
}

pub(crate) fn starter_manifest(manifest: &str) -> StarterManifest {
    let mut text = String::with_capacity(manifest.len());
    let mut lean = Vec::new();
    let mut features = Vec::new();
    let mut section = String::new();
    let dropped = |section: &str| {
        let table = section.trim_matches(|c| c == '[' || c == ']');
        ["workspace", "patch", "profile"]
            .iter()
            .any(|name| table == *name || table.starts_with(&format!("{name}.")))
    };
    let lines: Vec<&str> = manifest.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_string();
        }
        if section == "[workspace.dependencies]"
            && let Some((name, value)) = trimmed.split_once('=')
        {
            let name = name.trim().to_string();
            if value.replace(' ', "").contains("default-features=false") {
                lean.push(name.clone());
            }
            if let Some(list) = value
                .split_once("features")
                .and_then(|(_, rest)| rest.split_once('['))
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(list, _)| list.trim())
                .filter(|list| !list.is_empty())
            {
                features.push((name, list.to_string()));
            }
        }
        // A comment just above a dropped table goes with it.
        let next_header = lines[i + 1..]
            .iter()
            .map(|line| line.trim())
            .find(|line| !line.starts_with('#'));
        let comment_for_dropped = trimmed.starts_with('#')
            && next_header.is_some_and(|next| next.starts_with('[') && dropped(next));
        if dropped(&section) || comment_for_dropped {
            continue;
        }
        if trimmed.is_empty() && (text.is_empty() || text.ends_with("\n\n")) {
            continue;
        }
        text.push_str(line);
        text.push('\n');
    }
    while text.ends_with("\n\n") {
        text.pop();
    }
    StarterManifest {
        text,
        lean,
        features,
    }
}

/// The Rust files under `src/` of template `id`'s starter at `source`, from the cache only:
/// `None` when that commit is not cached.
pub(crate) fn cached_sources(
    root: &Path,
    id: &str,
    source: &StarterRef,
) -> Option<Vec<(String, String)>> {
    let cache = root.join(TEMPLATE_CACHE).join(format!("{id}.git"));
    if !has_commit(&cache, &source.rev) {
        return None;
    }
    list_tree(&cache, &source.rev)?
        .iter()
        .map(String::as_str)
        .filter(|path| path.starts_with("src/") && path.ends_with(".rs"))
        .map(|path| Some((path.to_string(), show_file(&cache, &source.rev, path)?)))
        .collect()
}
