//! Starter templates with code (MCP-18): a crate under `engine/templates/` that the engine's
//! checks build and test on their own, copied into a new game with the game's names.
//!
//! A template's files come from the engine checkout: the working tree for a game in the
//! engine's workspace, and the commit a game in its own repository pins, so a game starts from
//! the template its engine commit was tested with. Its names are placeholders that are valid
//! where they stand, so the template builds in place ([`template_placeholders`]).

use std::fs;
use std::path::Path;

use super::data::Template;
use super::plan::{plugin_name, Plan};
use super::repository::{check_commit, git_file, run_git};
use super::NewGameError;

/// Where template crates live, relative to `engine/`.
pub const TEMPLATES_DIR: &str = "templates";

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

/// The `[package.metadata.euc]` table, which the engine workspace's checks read: a game's
/// manifest has none, as the scaffold's own does not.
pub(crate) fn without_engine_metadata(manifest: &str) -> String {
    let mut out = String::with_capacity(manifest.len());
    let mut skipping = false;
    let mut lines = manifest.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            skipping = trimmed == "[package.metadata.euc]";
        }
        // A comment just above the table goes with it.
        let comment_for_table = trimmed.starts_with('#')
            && lines
                .peek()
                .is_some_and(|next| next.trim() == "[package.metadata.euc]");
        if skipping || comment_for_table {
            continue;
        }
        if trimmed.is_empty() && out.ends_with("\n\n") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Template `template`'s crate files (paths relative to its folder, and contents) from the
/// engine checkout at `root`: the working tree when `rev` is `None`, else that commit. Every
/// file under `engine/<crate_dir>/` but `target/`, sorted by path. A template with no crate has
/// no files.
pub fn template_files(
    root: &Path,
    template: &Template,
    rev: Option<&str>,
) -> Result<Vec<(String, String)>, NewGameError> {
    let Some(crate_dir) = &template.crate_dir else {
        return Ok(Vec::new());
    };
    let folder = format!("engine/{}", crate_dir.trim_end_matches('/'));
    let mut files = match rev {
        None => {
            let mut files = Vec::new();
            read_tree(&root.join(&folder), "", &mut files)?;
            files
        }
        Some(rev) => {
            check_commit(root, rev)?;
            let listed = run_git(
                root,
                &[
                    "ls-tree",
                    "-r",
                    "--name-only",
                    rev,
                    "--",
                    &format!("{folder}/"),
                ],
            )
            .unwrap_or_default();
            let mut files = Vec::new();
            for path in listed.lines().filter(|line| !line.is_empty()) {
                let Some(relative) = path.strip_prefix(&format!("{folder}/")) else {
                    continue;
                };
                if relative.starts_with("target/") {
                    continue;
                }
                let text = git_file(root, rev, path)?.ok_or_else(|| {
                    NewGameError::Engine(format!("{path} at commit {rev} does not read"))
                })?;
                files.push((relative.to_string(), text));
            }
            files
        }
    };
    if !files.iter().any(|(path, _)| path == "Cargo.toml") {
        let at = rev.map_or("the working tree".to_string(), |rev| {
            format!("commit {rev}")
        });
        return Err(NewGameError::Engine(format!(
            "{at} has no {} template crate in {folder}/",
            template.id
        )));
    }
    files.sort();
    Ok(files)
}

/// Every file under `dir` but `target/`, as (path relative to the template, text).
fn read_tree(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<(String, String)>,
) -> Result<(), NewGameError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(NewGameError::io(dir, err)),
    };
    for entry in entries {
        let entry = entry.map_err(|err| NewGameError::io(dir, err))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let relative = format!("{prefix}{name}");
        if path.is_dir() {
            if prefix.is_empty() && name == "target" {
                continue;
            }
            read_tree(&path, &format!("{relative}/"), out)?;
        } else {
            let text = fs::read_to_string(&path).map_err(|err| NewGameError::io(&path, err))?;
            out.push((relative, text));
        }
    }
    Ok(())
}
