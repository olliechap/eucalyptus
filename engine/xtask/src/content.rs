//! `xtask check-deps`'s content check (BUILD-26): no game content in the engine repository,
//! checked by the shapes game content arrives in rather than by its names. A list of titles
//! would have to write the titles into the engine, so each game keeps its own denylist in its
//! own repository, and this check refuses:
//!
//! - a crate under `engine/crates`, or a member of the engine workspace (`members` in
//!   `engine/Cargo.toml`, less its `exclude`) anywhere, whose package name does not start with
//!   `euc_`, unless it sits under a `fixtures/` folder or is the workspace's own `xtask`
//!   (BUILD-38); a member whose manifest has been deleted from the worktree is reported as
//!   deleted;
//! - any path under `engine/games/`, `games/` or `docs/game/`, and any file named `game.ron`;
//! - a file under `engine/content/` that `engine/content/manifest.ron` does not list with its
//!   origin;
//! - a binary asset file (image, audio, font, model or archive) outside `engine/content/` and
//!   `engine/licence_texts/` that no entry of `engine/asset-allowlist.ron` covers with a reason.
//!
//! The files checked are the repository's tracked and untracked, not ignored, files (`git
//! ls-files`), so a new file fails before it is committed; outside a git checkout, the tree is
//! walked, leaving out `.git` and `target`.

use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// Lists every file under `engine/content/` with where it came from.
pub const CONTENT_MANIFEST: &str = "engine/content/manifest.ron";

/// The binary asset files allowed outside `engine/content/` and `engine/licence_texts/`.
pub const ASSET_ALLOWLIST: &str = "engine/asset-allowlist.ron";

/// Folders game content would arrive in, from the repository root.
const GAME_FOLDERS: [&str; 3] = ["engine/games/", "games/", "docs/game/"];

/// Where binary assets may live without an allowlist entry.
const ASSET_FOLDERS: [&str; 2] = ["engine/content/", "engine/licence_texts/"];

/// Extensions of image, audio, font, model and archive files, lower case.
const ASSET_EXTENSIONS: &[&str] = &[
    // Images.
    "png", "jpg", "jpeg", "gif", "bmp", "tga", "tif", "tiff", "dds", "ktx", "ktx2", "exr", "hdr",
    "webp", "psd", "basis", "avif", "svg", // Audio.
    "wav", "ogg", "mp3", "flac", "opus", "aif", "aiff", "m4a", "wma", "mid", "midi", // Fonts.
    "ttf", "otf", "ttc", "woff", "woff2", // Models.
    "gltf", "glb", "fbx", "obj", "dae", "blend", "usd", "usda", "usdc", "usdz", "3ds", "ply",
    "stl", // Archives and packages.
    "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "pak", "mpak",
];

#[derive(Deserialize)]
struct ContentManifest {
    files: Vec<ContentEntry>,
}

#[derive(Deserialize)]
struct ContentEntry {
    /// A file under `engine/content/`, or a folder ending in `/` that covers what is under it.
    path: String,
    origin: String,
}

#[derive(Deserialize)]
struct AssetAllowlist {
    allow: Vec<AllowEntry>,
}

#[derive(Deserialize)]
struct AllowEntry {
    /// A path from the repository root; `*` matches within one folder and `**` across folders.
    path: String,
    why: String,
}

/// Checks the repository at `repo`. Returns how many files were checked, or every refusal,
/// one a line, each naming its path.
pub fn check_content(repo: &Path) -> Result<usize, String> {
    let files = list_files(repo)?;
    let mut errors = Vec::new();

    for file in &files {
        if let Some(folder) = GAME_FOLDERS.iter().find(|f| file.starts_with(*f)) {
            errors.push(format!(
                "{file}: game content belongs in the game's own repository, not under {folder}"
            ));
        }
        if file.rsplit('/').next() == Some("game.ron") {
            errors.push(format!(
                "{file}: a game.ron describes a game, which belongs in the game's own repository"
            ));
        }
    }

    check_crates(repo, &files, &mut errors);
    check_content_manifest(repo, &files, &mut errors);
    check_assets(repo, &files, &mut errors);

    if errors.is_empty() {
        Ok(files.len())
    } else {
        errors.sort();
        errors.dedup();
        Err(format!(
            "content check failed (BUILD-26; docs/games.md says where game content goes):\n  {}",
            errors.join("\n  ")
        ))
    }
}

/// The engine workspace's manifest, from the repository root.
const WORKSPACE_MANIFEST: &str = "engine/Cargo.toml";

/// The one workspace member that is not an engine crate: the workspace's own task runner.
const TOOL_MEMBER: &str = "engine/xtask/Cargo.toml";

/// A crate under `engine/crates`, and every member of the engine workspace, must be an engine
/// crate (`euc_`), unless it is a test fixture or the workspace's `xtask`.
fn check_crates(repo: &Path, files: &[String], errors: &mut Vec<String>) {
    let mut manifests: Vec<String> = files
        .iter()
        .filter(|f| f.starts_with("engine/crates/") && f.ends_with("/Cargo.toml"))
        .cloned()
        .collect();
    match std::fs::read_to_string(repo.join(WORKSPACE_MANIFEST)) {
        Ok(text) => {
            let excluded = workspace_list(&text, "exclude");
            for member in workspace_list(&text, "members") {
                let pattern = format!("engine/{}/Cargo.toml", member.trim_end_matches('/'));
                if excluded.iter().any(|e| {
                    let e = format!("engine/{}/", e.trim_end_matches('/'));
                    pattern.starts_with(&e) || glob_match(&format!("{e}Cargo.toml"), &pattern)
                }) {
                    continue;
                }
                if pattern.contains('*') {
                    manifests.extend(files.iter().filter(|f| glob_match(&pattern, f)).cloned());
                } else {
                    manifests.push(pattern);
                }
            }
        }
        // A tree with no engine workspace (a fixture) has only its engine/crates.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => errors.push(format!("{WORKSPACE_MANIFEST}: cannot read: {err}")),
    }
    manifests.sort();
    manifests.dedup();
    for file in &manifests {
        if file == TOOL_MEMBER || file.split('/').any(|part| part == "fixtures") {
            continue;
        }
        let text = match std::fs::read_to_string(repo.join(file)) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                errors.push(format!(
                    "{file}: deleted: a workspace member's manifest is not in the worktree \
                     (remove it from {WORKSPACE_MANIFEST}'s members, or restore it)"
                ));
                continue;
            }
            Err(err) => {
                errors.push(format!("{file}: cannot read: {err}"));
                continue;
            }
        };
        match package_name(&text) {
            Some(name) if name.starts_with("euc_") => {}
            Some(name) => errors.push(format!(
                "{file}: package `{name}` is not an engine crate; workspace members and crates \
                 under engine/crates are named euc_*, and a game is a plugin crate in its own \
                 repository"
            )),
            None => {}
        }
    }
}

/// The strings of the `[workspace]` table's array `key` (`members`, `exclude`) in a manifest,
/// which may span lines and carry comments.
fn workspace_list(toml: &str, key: &str) -> Vec<String> {
    let mut in_workspace = false;
    let mut collecting = false;
    let mut out = Vec::new();
    for line in toml.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if !collecting {
            if line.starts_with('[') && !line.starts_with("[\"") {
                in_workspace = line == "[workspace]";
                continue;
            }
            let Some((k, rest)) = line.split_once('=') else {
                continue;
            };
            if !in_workspace || k.trim() != key {
                continue;
            }
            collecting = true;
            let rest = rest.trim();
            collecting &= !take_strings(rest.trim_start_matches('['), &mut out);
            continue;
        }
        collecting = !take_strings(line, &mut out);
    }
    out
}

/// Pushes the quoted strings of one line of an array; true when the line closes the array.
fn take_strings(line: &str, out: &mut Vec<String>) -> bool {
    let mut rest = line;
    loop {
        let quote = rest.find('"');
        let close = rest.find(']');
        match (quote, close) {
            (Some(q), c) if c.is_none_or(|c| q < c) => {
                let after = &rest[q + 1..];
                let Some(end) = after.find('"') else {
                    return false;
                };
                out.push(after[..end].to_string());
                rest = &after[end + 1..];
            }
            (_, Some(_)) => return true,
            (_, None) => return false,
        }
    }
}

/// The `name` of a manifest's `[package]` table.
fn package_name(toml: &str) -> Option<String> {
    let mut in_package = false;
    for line in toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "name" {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// Every file under `engine/content/` is listed in the content manifest with its origin, and
/// every entry names something that is there.
fn check_content_manifest(repo: &Path, files: &[String], errors: &mut Vec<String>) {
    let content: Vec<&str> = files
        .iter()
        .filter_map(|f| f.strip_prefix("engine/content/"))
        .filter(|f| format!("engine/content/{f}") != CONTENT_MANIFEST)
        .collect();
    if content.is_empty() {
        return;
    }
    let manifest: ContentManifest = match read_ron(repo, CONTENT_MANIFEST) {
        Ok(manifest) => manifest,
        Err(err) => {
            errors.push(err);
            return;
        }
    };
    for entry in &manifest.files {
        if entry.origin.trim().is_empty() {
            errors.push(format!(
                "{CONTENT_MANIFEST}: `{}` has no origin; say where it came from and its licence",
                entry.path
            ));
        }
        if !content.iter().any(|f| covers(&entry.path, f)) {
            errors.push(format!(
                "{CONTENT_MANIFEST}: `{}` is listed but nothing under engine/content/ matches it",
                entry.path
            ));
        }
    }
    for file in content {
        let listed = manifest
            .files
            .iter()
            .any(|entry| covers(&entry.path, file) && !entry.origin.trim().is_empty());
        if !listed {
            errors.push(format!(
                "engine/content/{file}: not listed with its origin in {CONTENT_MANIFEST}"
            ));
        }
    }
}

/// A manifest path covers a file when it names it, or names a folder (`/` at the end) it is in.
fn covers(entry: &str, file: &str) -> bool {
    if entry.ends_with('/') {
        file.starts_with(entry)
    } else {
        entry == file
    }
}

/// Binary assets live in `engine/content/` or `engine/licence_texts/`, or have an allowlist
/// entry that says why.
fn check_assets(repo: &Path, files: &[String], errors: &mut Vec<String>) {
    let assets: Vec<&String> = files
        .iter()
        .filter(|f| is_asset(f) && !ASSET_FOLDERS.iter().any(|folder| f.starts_with(folder)))
        .collect();
    let allowlist = if repo.join(ASSET_ALLOWLIST).exists() {
        match read_ron::<AssetAllowlist>(repo, ASSET_ALLOWLIST) {
            Ok(list) => list.allow,
            Err(err) => {
                errors.push(err);
                return;
            }
        }
    } else {
        Vec::new()
    };
    for entry in &allowlist {
        if entry.why.trim().is_empty() {
            errors.push(format!(
                "{ASSET_ALLOWLIST}: `{}` has no reason; say why these files are in the engine",
                entry.path
            ));
        }
        if !assets.iter().any(|f| glob_match(&entry.path, f)) {
            errors.push(format!(
                "{ASSET_ALLOWLIST}: `{}` matches no binary asset outside engine/content/",
                entry.path
            ));
        }
    }
    for file in assets {
        let allowed = allowlist
            .iter()
            .any(|entry| glob_match(&entry.path, file) && !entry.why.trim().is_empty());
        if !allowed {
            errors.push(format!(
                "{file}: a binary asset outside engine/content/ and engine/licence_texts/; move \
                 it, or add an entry to {ASSET_ALLOWLIST} that says why it is here"
            ));
        }
    }
}

fn is_asset(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            let ext = ext.to_ascii_lowercase();
            ASSET_EXTENSIONS.contains(&ext.as_str())
        }
        _ => false,
    }
}

/// Matches `path` against `pattern`, folder by folder: `*` matches within one folder name and
/// `**` matches any number of folders.
fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    match_parts(&pattern, &path)
}

fn match_parts(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| match_parts(rest, &path[skip..])),
        Some((part, rest)) => match path.split_first() {
            Some((name, path_rest)) => match_name(part, name) && match_parts(rest, path_rest),
            None => false,
        },
    }
}

/// `*` in a folder or file name matches any run of characters.
fn match_name(pattern: &str, name: &str) -> bool {
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let pieces: Vec<&str> = pieces.collect();
    let Some((last, middle)) = pieces.split_last() else {
        return rest.is_empty();
    };
    for piece in middle {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

fn read_ron<T: for<'de> Deserialize<'de>>(repo: &Path, file: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(repo.join(file)).map_err(|err| format!("{file}: {err}"))?;
    ron::from_str(&text).map_err(|err| format!("{file}: {err}"))
}

/// The repository's files, `/`-separated from `repo`, sorted.
fn list_files(repo: &Path) -> Result<Vec<String>, String> {
    let from_git = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output();
    let in_checkout = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--show-prefix"])
        .output();
    // Only the checkout's own root: a fixture tree inside another repository is walked.
    let at_root = matches!(&in_checkout, Ok(out) if out.status.success() && out.stdout.trim_ascii().is_empty());
    let mut files = match from_git {
        Ok(out) if out.status.success() && at_root => out
            .stdout
            .split(|b| *b == 0)
            .filter(|f| !f.is_empty())
            .map(|f| String::from_utf8_lossy(f).into_owned())
            // A tracked file deleted in the working tree is no longer content.
            .filter(|f| repo.join(f).is_file())
            .collect(),
        _ => {
            let mut files = Vec::new();
            walk(repo, "", &mut files)?;
            files
        }
    };
    files.sort();
    files.dedup();
    Ok(files)
}

fn walk(root: &Path, prefix: &str, files: &mut Vec<String>) -> Result<(), String> {
    let dir = root.join(prefix);
    let entries = std::fs::read_dir(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("{}: {err}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || name == "target" {
            continue;
        }
        let path = format!("{prefix}{name}");
        let kind = entry.file_type().map_err(|err| format!("{path}: {err}"))?;
        if kind.is_dir() {
            walk(root, &format!("{path}/"), files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A fixture tree in a fresh temporary folder, removed when dropped.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Tree {
            let dir = std::env::temp_dir()
                .join(format!("euc-content-check-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let tree = Tree(dir);
            // The shapes a clean engine has: a crate, a listed content file, an allowed golden.
            tree.add(
                "engine/crates/core/euc_math/Cargo.toml",
                "[package]\nname = \"euc_math\"\n",
            );
            tree.add(
                "engine/crates/gameplay/euc_script/fixtures/plugin/Cargo.toml",
                "[package]\nname = \"script_fixture_plugin\"\n",
            );
            tree.add("engine/content/meshes/box.gltf", "{}");
            tree.add("engine/content/world/sample/cell.ron", "()");
            tree.add(
                CONTENT_MANIFEST,
                r#"(files: [
                    (path: "meshes/box.gltf", origin: "made for the engine, CC0-1.0"),
                    (path: "world/sample/", origin: "written for the engine's tests"),
                ])"#,
            );
            tree.add("engine/licence_texts/notice.txt", "text");
            tree.add("engine/crates/ui/euc_ui/tests/goldens/panel.png", "png");
            tree.add(
                ASSET_ALLOWLIST,
                r#"(allow: [
                    (path: "engine/crates/*/*/tests/goldens/*.png", why: "rendered goldens"),
                ])"#,
            );
            tree
        }

        fn add(&self, path: &str, text: &str) {
            let file = self.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn check(&self) -> Result<usize, String> {
            check_content(&self.0)
        }

        /// The check fails, naming `path`.
        fn refuses(&self, path: &str) {
            let err = self.check().expect_err("the check should fail");
            assert!(err.contains(path), "{path} not named in:\n{err}");
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_clean_tree_passes() {
        let tree = Tree::new("clean");
        assert_eq!(tree.check(), Ok(8));
    }

    #[test]
    fn a_crate_not_named_euc_is_refused_unless_it_is_a_fixture() {
        let tree = Tree::new("crate");
        tree.add(
            "engine/crates/gameplay/racer/Cargo.toml",
            "[package]\nname = \"racer\"\nversion = \"0.1.0\"\n",
        );
        tree.refuses("engine/crates/gameplay/racer/Cargo.toml");
        let fixture = Tree::new("crate-fixture");
        fixture.add(
            "engine/crates/gameplay/euc_x/fixtures/a/Cargo.toml",
            "[package]\nname = \"a\"\n",
        );
        assert!(fixture.check().is_ok());
    }

    #[test]
    fn a_workspace_member_outside_engine_crates_is_refused_unless_excluded_or_a_fixture() {
        let tree = Tree::new("member");
        tree.add(
            WORKSPACE_MANIFEST,
            "[workspace]\nresolver = \"2\"\nexclude = [\"fuzz\"]\nmembers = [\n    \"xtask\",\n    \"xtask/fixtures/web_2d\", # a fixture\n    \"crates/core/euc_math\",\n    \"my_game\",\n    \"tools/*\",\n]\n\n[workspace.dependencies]\nmembers = [\"not\"]\n",
        );
        tree.add("engine/xtask/Cargo.toml", "[package]\nname = \"xtask\"\n");
        tree.add(
            "engine/xtask/fixtures/web_2d/Cargo.toml",
            "[package]\nname = \"web_smoke_2d\"\n",
        );
        tree.add(
            "engine/my_game/Cargo.toml",
            "[package]\nname = \"my_game\"\n",
        );
        tree.add(
            "engine/tools/racer/Cargo.toml",
            "[package]\nname = \"racer\"\n",
        );
        tree.add(
            "engine/tools/euc_ok/Cargo.toml",
            "[package]\nname = \"euc_ok\"\n",
        );
        tree.add("engine/fuzz/Cargo.toml", "[package]\nname = \"fuzz\"\n");
        let err = tree.check().unwrap_err();
        assert!(
            err.contains("engine/my_game/Cargo.toml: package `my_game`"),
            "{err}"
        );
        assert!(
            err.contains("engine/tools/racer/Cargo.toml: package `racer`"),
            "{err}"
        );
        for passed in ["xtask", "web_smoke_2d", "euc_ok", "fuzz", "not"] {
            assert!(!err.contains(&format!("`{passed}`")), "{passed}: {err}");
        }
        assert_eq!(err.lines().count(), 3, "{err}");
    }

    #[test]
    fn a_member_whose_manifest_was_deleted_is_reported_as_deleted() {
        let tree = Tree::new("deleted");
        tree.add(
            WORKSPACE_MANIFEST,
            "[workspace]\nmembers = [\"crates/core/euc_math\", \"crates/core/euc_gone\"]\n",
        );
        let err = tree.check().unwrap_err();
        assert!(
            err.contains("engine/crates/core/euc_gone/Cargo.toml: deleted"),
            "{err}"
        );
        assert!(!err.contains("cannot read"), "{err}");
    }

    #[test]
    fn the_workspace_lists_read_across_lines_and_comments() {
        let toml = "[package]\nmembers = [\"no\"]\n[workspace]\nexclude = [\"fuzz\", \"b\"]\nmembers = [\n  \"a\", # one\n  # \"commented\",\n  \"c/d\"\n]\n";
        assert_eq!(workspace_list(toml, "members"), ["a", "c/d"]);
        assert_eq!(workspace_list(toml, "exclude"), ["fuzz", "b"]);
    }

    #[test]
    fn game_folders_and_game_ron_are_refused() {
        for path in [
            "engine/games/racer/src/lib.rs",
            "games/racer/README.md",
            "docs/game/design.md",
            "engine/crates/gameplay/euc_x/data/game.ron",
        ] {
            let tree = Tree::new("game-folder");
            tree.add(path, "x");
            tree.refuses(path);
        }
    }

    #[test]
    fn unlisted_content_is_refused() {
        let tree = Tree::new("unlisted");
        tree.add("engine/content/textures/hero.ron", "()");
        tree.refuses("engine/content/textures/hero.ron");
    }

    #[test]
    fn content_listed_without_an_origin_is_refused() {
        let tree = Tree::new("no-origin");
        tree.add(
            CONTENT_MANIFEST,
            r#"(files: [
                (path: "meshes/box.gltf", origin: " "),
                (path: "world/sample/", origin: "written for the engine's tests"),
            ])"#,
        );
        tree.refuses("engine/content/meshes/box.gltf");
    }

    #[test]
    fn a_stale_manifest_entry_is_refused() {
        let tree = Tree::new("stale");
        tree.add(
            CONTENT_MANIFEST,
            r#"(files: [
                (path: "meshes/box.gltf", origin: "made for the engine, CC0-1.0"),
                (path: "world/sample/", origin: "written for the engine's tests"),
                (path: "fonts/gone.ttf", origin: "removed"),
            ])"#,
        );
        tree.refuses("fonts/gone.ttf");
    }

    #[test]
    fn a_binary_asset_outside_content_is_refused_unless_allowed() {
        for path in [
            "engine/crates/gameplay/euc_x/assets/hero.PNG",
            "engine/crates/audio/euc_x/tests/hit.ogg",
            "docs/art/logo.ttf",
            "engine/crates/x/euc_y/tests/level.glb",
            "verify/drop.zip",
        ] {
            let tree = Tree::new("asset");
            tree.add(path, "bytes");
            tree.refuses(path);
        }
    }

    #[test]
    fn an_allowlist_entry_needs_a_reason_and_a_match() {
        let tree = Tree::new("allow-why");
        tree.add(
            ASSET_ALLOWLIST,
            r#"(allow: [(path: "engine/crates/*/*/tests/goldens/*.png", why: "")])"#,
        );
        tree.refuses("engine/crates/ui/euc_ui/tests/goldens/panel.png");
        let stale = Tree::new("allow-stale");
        stale.add(
            ASSET_ALLOWLIST,
            r#"(allow: [
                (path: "engine/crates/*/*/tests/goldens/*.png", why: "rendered goldens"),
                (path: "engine/old/*.png", why: "gone"),
            ])"#,
        );
        stale.refuses("engine/old/*.png");
    }

    #[test]
    fn globs_match_by_folder() {
        assert!(glob_match("a/*/c.png", "a/b/c.png"));
        assert!(!glob_match("a/*/c.png", "a/b/x/c.png"));
        assert!(glob_match("a/**/c.png", "a/b/x/c.png"));
        assert!(glob_match("a/**/c.png", "a/c.png"));
        assert!(glob_match("a/*.png", "a/c.png"));
        assert!(!glob_match("a/*.png", "a/c.png.txt"));
        assert!(glob_match("a/x*y*z", "a/x1y2z"));
        assert!(!glob_match("a/x*y*z", "a/x1z"));
    }

    #[test]
    fn the_repository_passes() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        if let Err(err) = check_content(&repo) {
            panic!("{err}");
        }
    }
}
