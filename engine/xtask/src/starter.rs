//! `xtask starter-check <id>` (MCP-21): a starter template's crate built and tested against the
//! engine working tree, before the engine moves `new-game.ron`'s pin or changes API a starter
//! uses. A starter's own checks run only at the engine commit it pins; this finds a breaking
//! engine change before someone makes a game.
//!
//! The starter is read at the commit `new-game.ron` records, through the new-game flow's cache
//! (MCP-18), into `target/starter-check/<id>/`. Its manifest gains a `[patch]` table that points
//! every engine crate at the working tree, and it starts from the engine's `Cargo.lock`. It is
//! then tested, linted, run with `--shot`, and its tree checked against the `euc_client` `LEAN`
//! row, with the features the starter itself turns on.
//!
//! With `--web` (MCP-34) it then plays the starter in a browser: its `content/` is cooked as a
//! game made from it would cook it (the template's settings in `config/`, the working tree's
//! release cook), since a browser build always fetches `content.mpak` beside the page (IO-16),
//! and the starter is built with `xtask web` around that package and played by the browser smoke
//! (VER-31).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use euc_knowledge::new_game::NewGame;

use crate::server::LEAN;

/// What `starter-check` was asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub template: String,
    pub template_git: Option<String>,
    pub template_rev: Option<String>,
    /// A starter that cannot be fetched is skipped with a message, not failed: for the nightly
    /// pipeline on a machine with no network or credential.
    pub skip_offline: bool,
    /// Also cook the starter's content, build it for the browser and play it in headless
    /// Chromium (MCP-34).
    pub web: bool,
}

pub const USAGE: &str = "cargo run -p xtask -- starter-check <template id> [--template-git URL] [--template-rev REV] [--skip-offline] [--web]";

/// The package the web check cooks and serves, relative to the check folder: where a release
/// cook for `pc-client` writes it.
pub const COOKED_PACKAGE: &str = ".eucalyptus/cooked/pc-client/content.mpak";

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Args::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--template-git" => out.template_git = Some(args.next().ok_or(USAGE)?),
                "--template-rev" => out.template_rev = Some(args.next().ok_or(USAGE)?),
                "--skip-offline" => out.skip_offline = true,
                "--web" => out.web = true,
                other if other.starts_with('-') || !out.template.is_empty() => {
                    return Err(format!("unknown argument {other}; usage: {USAGE}"));
                }
                other => out.template = other.to_string(),
            }
        }
        if out.template.is_empty() {
            return Err(format!("name a template; usage: {USAGE}"));
        }
        Ok(out)
    }
}

/// How a check ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// The starter could not be fetched and `--skip-offline` was given.
    Skipped(String),
}

/// Runs the check from the engine workspace at `engine` (the folder holding `Cargo.toml`).
pub fn run(engine: &Path, args: &Args) -> Result<Outcome, String> {
    let dir = engine.join("target/starter-check").join(&args.template);
    let game = NewGame::load(&engine.join("..")).map_err(|err| err.to_string())?;
    if args.web
        && let Some(missing) = crate::web::smoke_missing(engine)
    {
        return Err(format!(
            "starter-check {}: the web check cannot run here: {missing}",
            args.template
        ));
    }
    if let Some(skipped) = prepare(game, engine, args, &dir)? {
        return Ok(Outcome::Skipped(skipped));
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| engine.join("target"));
    let run_step = |step: &str, mut command: Command| -> Result<String, String> {
        println!("== starter-check {}: {step}", args.template);
        let output = command
            .output()
            .map_err(|err| format!("cargo {step}: {err}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() {
            return Err(format!(
                "starter-check {}: {step} failed\n{stdout}{}",
                args.template,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(stdout)
    };
    let cargo =
        |step: &str, cargo_args: &[&str]| run_step(step, cargo_command(&dir, &target, cargo_args));
    cargo("test", &["test"])?;
    cargo(
        "clippy",
        &["clippy", "--all-targets", "--", "-D", "warnings"],
    )?;
    let shot = dir.join("target-shot.png");
    let shot = shot.to_string_lossy().into_owned();
    cargo("shot", &["run", "--", "--shot", &shot])?;
    let tree = cargo("lean", &["tree", "-e", "normal,dev", "--prefix", "none"])?;
    let banned = lean_list();
    let found = linked(&tree, &banned);
    if !found.is_empty() {
        return Err(format!(
            "starter-check {}: the starter links {} against the working tree; a 2D game must not (the euc_client LEAN row)",
            args.template,
            found.join(", ")
        ));
    }
    if args.web {
        run_step("cook", cook_command(engine, &dir, &target))?;
        let package = dir.join(COOKED_PACKAGE);
        if !package.is_file() {
            return Err(format!(
                "starter-check {}: the cook wrote no {}",
                args.template,
                package.display()
            ));
        }
        println!("== starter-check {}: web", args.template);
        let web = web_args(&dir, &target);
        let built = crate::web::run(engine, &web)?;
        let shot = web.smoke.as_deref().unwrap_or(Path::new("web-shot.png"));
        let smoke = crate::web::smoke(&built.dir, shot, false)
            .map_err(|err| format!("starter-check {}: {err}", args.template))?;
        for warning in &smoke.warnings {
            println!("  page warning: {warning}");
        }
        println!(
            "starter-check {}: played in the browser: {} and {}",
            args.template,
            smoke.shot.display(),
            smoke.resized.display()
        );
    }
    Ok(Outcome::Passed)
}

/// The working tree's release cook of the check folder's `content/` for `pc-client`, run in the
/// engine workspace, which writes [`COOKED_PACKAGE`]: the cook a game made from the starter runs
/// before its web build.
fn cook_command(engine: &Path, dir: &Path, target: &Path) -> Command {
    let mut command = cargo_command(
        engine,
        target,
        &[
            "run",
            "-q",
            "-p",
            "euc_asset_pipeline",
            "--bin",
            "eucalyptus-cook",
            "--",
            "cook",
            "--project",
        ],
    );
    command
        .arg(dir)
        .args(["--target", "pc-client", "--release"]);
    command
}

/// `xtask web`'s arguments for the check folder `dir`: its manifest, the cooked package beside
/// the page, the smoke's screenshot, and every cargo command in the check's target folder with
/// no prompt.
fn web_args(dir: &Path, target: &Path) -> crate::web::Args {
    crate::web::Args {
        manifest_path: dir.join("Cargo.toml"),
        out: dir.join("web"),
        content: Some(dir.join(COOKED_PACKAGE)),
        smoke: Some(dir.join("web-shot.png")),
        cargo_env: step_env(target),
        ..crate::web::Args::default()
    }
}

/// Saves the live settings `template` sets in `new-game.ron` into `dir/config/`, as
/// `games_create` saves them in a new game; returns the files written.
pub fn template_config(game: &NewGame, template: &str, dir: &Path) -> Result<Vec<PathBuf>, String> {
    let config = dir.join("config");
    let mut written: Vec<PathBuf> = Vec::new();
    let Some(template) = game.data.templates.iter().find(|t| t.id == template) else {
        return Ok(written);
    };
    for (key, value) in &template.settings {
        if !game
            .catalogue
            .setting(key)
            .is_some_and(|setting| setting.live)
        {
            continue;
        }
        let path =
            euc_knowledge::settings::save_value(&config, &game.catalogue, key, Some(value.clone()))
                .map_err(|err| format!("{}: {key}: {err}", config.display()))?;
        if !written.contains(&path) {
            written.push(path);
        }
    }
    Ok(written)
}

/// Writes the starter into `dir`, ready to build against the working tree: its files with the
/// `[patch]` table, the engine's lock, and `.cargo/config.toml` so Cargo fetches through the git
/// command line and its credential helpers. `Some(why)` when the starter could not be fetched
/// and `--skip-offline` was given.
pub fn prepare(
    mut game: NewGame,
    engine: &Path,
    args: &Args,
    dir: &Path,
) -> Result<Option<String>, String> {
    game.template_git.clone_from(&args.template_git);
    game.template_rev.clone_from(&args.template_rev);
    let starter = game
        .starter(&args.template)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| format!("the {} template has no starter repository", args.template))?;
    let files = match game.starter_files(&starter) {
        Ok(files) => files,
        Err(err) if args.skip_offline => {
            return Ok(Some(format!(
                "starter-check {}: skipped, the starter could not be fetched ({err}). A skipped run proves nothing",
                args.template
            )));
        }
        Err(err) => return Err(err.to_string()),
    };
    let engine_manifest = fs::read_to_string(engine.join("Cargo.toml"))
        .map_err(|err| format!("engine/Cargo.toml: {err}"))?;
    let crates = engine_crate_paths(&engine_manifest, engine);
    let _ = fs::remove_dir_all(dir);
    for (path, text) in &files.files {
        let text = if path == "Cargo.toml" {
            patched_manifest(text, &crates)?
        } else {
            text.clone()
        };
        write(&dir.join(path), &text)?;
    }
    for (path, bytes) in &files.binary {
        let path = dir.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    // The engine's own lock, as a bump starts from; Cargo adds what the starter needs.
    let lock = fs::read_to_string(engine.join("Cargo.lock"))
        .map_err(|err| format!("engine/Cargo.lock: {err}"))?;
    write(&dir.join("Cargo.lock"), &lock)?;
    write(&dir.join(".cargo/config.toml"), CARGO_CONFIG)?;
    template_config(&game, &args.template, dir)?;
    println!(
        "starter-check {}: {} at {} (pins engine {}), against the working tree in {}",
        args.template,
        starter.source.git,
        starter.source.rev,
        files.engine,
        dir.display()
    );
    Ok(None)
}

/// The check folder's Cargo configuration: fetch through the git command line, so git's own
/// credential helpers apply and nothing prompts, as a game's repository does.
const CARGO_CONFIG: &str = "[net]\ngit-fetch-with-cli = true\n";

/// One cargo step in `dir`: no prompt for a credential, no terminal input, so a step that
/// needs one fails rather than waits.
fn cargo_command(dir: &Path, target: &Path, cargo_args: &[&str]) -> Command {
    let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    command
        .args(cargo_args)
        .current_dir(dir)
        .envs(step_env(target))
        .stdin(Stdio::null());
    command
}

/// The variables every cargo step runs with: the check's target folder, and no credential
/// prompt from git or Git Credential Manager.
fn step_env(target: &Path) -> Vec<(String, OsString)> {
    vec![
        ("CARGO_TARGET_DIR".into(), target.as_os_str().to_owned()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GCM_INTERACTIVE".into(), "never".into()),
    ]
}

/// The packages the `euc_client` `LEAN` row says a lean client must not link.
fn lean_list() -> Vec<&'static str> {
    LEAN.iter()
        .find(|(name, _)| *name == "euc_client")
        .map(|(_, banned)| banned.to_vec())
        .unwrap_or_default()
}

/// The names in `banned` that `tree` (`cargo tree --prefix none`) lists.
fn linked(tree: &str, banned: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| banned.contains(name))
        .map(str::to_string)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Every engine crate in the engine's `[workspace.dependencies]` (a `path = "crates/..."` line),
/// with its folder under `engine`.
pub fn engine_crate_paths(manifest: &str, engine: &Path) -> Vec<(String, PathBuf)> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.dependencies]";
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if !inside {
            continue;
        }
        let path = value
            .split_once("path")
            .and_then(|(_, rest)| rest.split('"').nth(1))
            .filter(|path| path.starts_with("crates/"));
        if let Some(path) = path {
            out.push((name.trim().to_string(), engine.join(path)));
        }
    }
    out
}

/// The starter's manifest with a `[patch."<engine git>"]` table pointing every engine crate at
/// `crates`, so the starter builds against the working tree with the features it asks for.
/// Every engine crate is patched, not only the starter's own, so the ones they pull in come
/// from the working tree too.
pub fn patched_manifest(manifest: &str, crates: &[(String, PathBuf)]) -> Result<String, String> {
    let git = engine_git(manifest)?;
    let mut out = manifest.trim_end().to_string();
    out.push_str(&format!(
        "\n\n# starter-check: every engine crate from the engine working tree.\n[patch.\"{git}\"]\n"
    ));
    for (name, path) in crates {
        let path = path.to_string_lossy().replace('\\', "/");
        out.push_str(&format!("{name} = {{ path = \"{path}\" }}\n"));
    }
    Ok(out)
}

/// The one git URL the starter's engine lines name.
fn engine_git(manifest: &str) -> Result<String, String> {
    let mut gits: Vec<String> = Vec::new();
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
        if let Some(git) = value
            .split_once("git")
            .and_then(|(_, rest)| rest.split('"').nth(1))
            && !gits.iter().any(|known| known == git)
        {
            gits.push(git.to_string());
        }
    }
    match gits.as_slice() {
        [git] => Ok(git.clone()),
        [] => Err("the starter's manifest names no engine crate by git".into()),
        _ => Err(format!(
            "the starter's engine lines name different repositories: {}",
            gits.join(", ")
        )),
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    fs::write(path, text).map_err(|err| format!("{}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STARTER: &str = r#"[package]
name = "template_x"

[dependencies]
euc_client = { workspace = true }

[workspace]
resolver = "3"

[workspace.dependencies]
euc_client = { git = "https://example.com/engine", rev = "0123456789abcdef0123456789abcdef01234567", default-features = false }
euc_kernel = { git = "https://example.com/engine", rev = "0123456789abcdef0123456789abcdef01234567" }
"#;

    #[test]
    fn every_engine_crate_is_patched_to_the_working_tree() {
        let engine = Path::new("/e");
        let crates = engine_crate_paths(
            "[workspace.dependencies]\neuc_client = { path = \"crates/core/euc_client\", default-features = false }\neuc_kernel = { path = \"crates/core/euc_kernel\" }\nserde = \"1\"\n\n[profile.dev]\ndebug = 0\n",
            engine,
        );
        assert_eq!(
            crates,
            [
                (
                    "euc_client".to_string(),
                    engine.join("crates/core/euc_client")
                ),
                (
                    "euc_kernel".to_string(),
                    engine.join("crates/core/euc_kernel")
                ),
            ]
        );
        let patched = patched_manifest(STARTER, &crates).unwrap();
        assert!(patched.starts_with(STARTER.trim_end()), "{patched}");
        assert!(patched.ends_with(
            "[patch.\"https://example.com/engine\"]\neuc_client = { path = \"/e/crates/core/euc_client\" }\neuc_kernel = { path = \"/e/crates/core/euc_kernel\" }\n"
        ), "{patched}");
    }

    #[test]
    fn a_starter_must_name_one_engine_repository() {
        let mixed = STARTER.replace(
            "euc_kernel = { git = \"https://example.com/engine\"",
            "euc_kernel = { git = \"https://example.com/fork\"",
        );
        assert!(patched_manifest(&mixed, &[])
            .unwrap_err()
            .contains("different"));
        let none = "[package]\nname = \"x\"\n";
        assert!(patched_manifest(none, &[])
            .unwrap_err()
            .contains("no engine crate"));
    }

    #[test]
    fn the_lean_check_reads_the_client_row() {
        let banned = lean_list();
        assert!(banned.contains(&"euc_lighting") && banned.contains(&"opusic-sys"));
        let tree = "template_x v0.1.0 (/s)\neuc_client v0.1.0 (/e)\nopusic-sys v0.5.0\nopusic-sys v0.5.0\n";
        assert_eq!(linked(tree, &banned), ["opusic-sys"]);
    }

    #[test]
    fn arguments() {
        let args = Args::parse(vec![
            "2d_top_down".into(),
            "--skip-offline".into(),
            "--template-rev".into(),
            "abc".into(),
            "--web".into(),
        ])
        .unwrap();
        assert_eq!(
            args,
            Args {
                template: "2d_top_down".into(),
                template_git: None,
                template_rev: Some("abc".into()),
                skip_offline: true,
                web: true,
            }
        );
        assert!(!Args::parse(vec!["2d_top_down".into()]).unwrap().web);
        assert!(Args::parse(vec![]).is_err());
        assert!(Args::parse(vec!["a".into(), "b".into()]).is_err());
    }

    /// The `file://` URL of the absolute folder `dir`, as `template_git` takes it: forward
    /// slashes, `file:///C:/...` on Windows, and other bytes than a URL's plain ones
    /// percent-encoded.
    fn file_url(dir: &Path) -> String {
        let path = dir.to_string_lossy().replace('\\', "/");
        let mut url = String::from("file://");
        if !path.starts_with('/') {
            url.push('/');
        }
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
                url.push(char::from(b));
            } else {
                url.push_str(&format!("%{b:02X}"));
            }
        }
        url
    }

    #[test]
    fn a_folder_is_named_by_a_file_url() {
        assert_eq!(file_url(Path::new("/tmp/a b")), "file:///tmp/a%20b");
        if cfg!(windows) {
            assert_eq!(
                file_url(Path::new(r"C:\Users\x\starter")),
                "file:///C:/Users/x/starter"
            );
        }
    }

    #[test]
    fn a_starter_that_cannot_be_fetched_fails_or_is_skipped() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let missing = std::env::temp_dir().join(format!("euc_no_starter_{}", std::process::id()));
        let mut args = Args {
            template: "2d_top_down".into(),
            template_git: Some(file_url(&missing)),
            template_rev: Some("0000000000000000000000000000000000000001".into()),
            skip_offline: false,
            web: false,
        };
        let err = run(&engine, &args).unwrap_err();
        assert!(err.contains("could not be fetched"), "{err}");
        args.skip_offline = true;
        match run(&engine, &args).unwrap() {
            Outcome::Skipped(why) => assert!(why.contains("skipped"), "{why}"),
            Outcome::Passed => panic!("an unfetchable starter cannot pass"),
        }
    }

    /// Runs git in `dir`; panics when it fails.
    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    #[test]
    fn a_starter_is_prepared_from_a_local_repository() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let base = std::env::temp_dir().join(format!("euc_starter_check_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let starter = base.join("starter");
        fs::create_dir_all(starter.join("src")).unwrap();
        fs::write(starter.join("Cargo.toml"), STARTER).unwrap();
        fs::write(
            starter.join("src/lib.rs"),
            "pub struct Template2dTopDownPlugin;\n",
        )
        .unwrap();
        fs::write(starter.join("README.md"), "the starter's own\n").unwrap();
        git(&starter, &["init", "-q"]);
        git(
            &starter,
            &["config", "uploadpack.allowAnySHA1InWant", "true"],
        );
        git(&starter, &["add", "-A"]);
        git(&starter, &["commit", "-q", "-m", "starter"]);
        let rev = String::from_utf8(
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&starter)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let args = Args {
            template: "2d_top_down".into(),
            template_git: Some(file_url(&starter)),
            template_rev: Some(rev.trim().into()),
            skip_offline: false,
            web: false,
        };
        let dir = base.join("check");
        // The fixture's commit goes into a cache of the test's own, not the project's.
        let mut game = NewGame::load(&engine.join("..")).unwrap();
        game.root = base.clone();
        assert_eq!(prepare(game, &engine, &args, &dir).unwrap(), None);
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains("[patch.\"https://example.com/engine\"]"),
            "{manifest}"
        );
        assert!(manifest.contains("euc_client = { path = "), "{manifest}");
        assert!(dir.join("src/lib.rs").is_file());
        assert!(!dir.join("README.md").exists());
        // The template's settings, as a game made from it has them (MCP-34).
        assert!(dir.join("config/audio-engine.ron").is_file());
        assert_eq!(
            fs::read_to_string(dir.join(".cargo/config.toml")).unwrap(),
            CARGO_CONFIG
        );
        assert!(CARGO_CONFIG.contains("git-fetch-with-cli = true"));
        assert_eq!(
            fs::read_to_string(dir.join("Cargo.lock")).unwrap(),
            fs::read_to_string(engine.join("Cargo.lock")).unwrap()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn cargo_steps_never_prompt() {
        let command = cargo_command(Path::new("/s"), Path::new("/t"), &["test"]);
        let envs: Vec<(String, String)> = command
            .get_envs()
            .filter_map(|(key, value)| {
                Some((
                    key.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        for (key, value) in [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")] {
            assert!(
                envs.iter().any(|(k, v)| k == key && v == value),
                "{key}: {envs:?}"
            );
        }
    }

    #[test]
    fn a_template_without_a_starter_is_refused() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let args = Args {
            template: "3d_fixed".into(),
            ..Args::default()
        };
        let err = run(&engine, &args).unwrap_err();
        assert!(err.contains("no starter repository"), "{err}");
    }

    fn envs(command: &Command) -> Vec<(String, String)> {
        command
            .get_envs()
            .filter_map(|(key, value)| {
                Some((
                    key.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect()
    }

    fn no_prompt(envs: &[(String, String)], target: &str) {
        for (key, value) in [
            ("CARGO_TARGET_DIR", target),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GCM_INTERACTIVE", "never"),
        ] {
            assert!(
                envs.iter().any(|(k, v)| k == key && v == value),
                "{key}: {envs:?}"
            );
        }
    }

    /// MCP-34: the check folder gets the template's live settings in `config/`, as a new game
    /// does, so its cook writes what the game's would.
    #[test]
    fn the_template_settings_go_into_the_check_folders_config() {
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let game = NewGame::load(&engine.join("..")).unwrap();
        let dir = std::env::temp_dir().join(format!("euc_starter_config_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let written = template_config(&game, "2d_top_down", &dir).unwrap();
        assert_eq!(written.len(), 2, "{written:?}");
        let audio = fs::read_to_string(dir.join("config/audio-engine.ron")).unwrap();
        assert!(
            audio.contains("\"snd.cook_opus\"") && audio.contains("false"),
            "{audio}"
        );
        let cook = fs::read_to_string(dir.join("config/asset-pipeline.ron")).unwrap();
        assert!(
            cook.contains("\"cook.color_images\"") && cook.contains("exact"),
            "{cook}"
        );
        let _ = fs::remove_dir_all(&dir);
        let bare = dir.with_extension("bare");
        assert!(template_config(&game, "3d_fixed", &bare)
            .unwrap()
            .is_empty());
        assert!(!bare.join("config").exists());
    }

    #[test]
    fn the_cook_is_the_engines_release_cook_of_the_check_folder() {
        let command = cook_command(Path::new("/e"), Path::new("/s"), Path::new("/t"));
        assert_eq!(command.get_current_dir(), Some(Path::new("/e")));
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args.join(" "),
            "run -q -p euc_asset_pipeline --bin eucalyptus-cook -- cook --project /s --target pc-client --release"
        );
        no_prompt(&envs(&command), "/t");
        // A release cook for pc-client writes its package here (`Cooker::cook`).
        assert!(COOKED_PACKAGE.ends_with("/pc-client/content.mpak"));
    }

    #[test]
    fn the_web_build_uses_the_cooked_package_and_never_prompts() {
        let dir = Path::new("/s");
        let args = web_args(dir, Path::new("/t"));
        assert_eq!(args.manifest_path, dir.join("Cargo.toml"));
        assert_eq!(args.out, dir.join("web"));
        assert_eq!(args.content, Some(dir.join(COOKED_PACKAGE)));
        assert_eq!(args.smoke, Some(dir.join("web-shot.png")));
        assert!(!args.fixture && args.serve.is_none() && args.bin.is_none());
        let envs: Vec<(String, String)> = args
            .cargo_env
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        no_prompt(&envs, "/t");
    }
}
