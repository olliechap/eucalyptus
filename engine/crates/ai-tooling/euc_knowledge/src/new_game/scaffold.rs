//! Writing a planned game: its crate (a plugin, and a program that opens the game's window and
//! that Play runs), manifest, settings, design notes and workspace entry.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

use super::plan::{Answers, Plan};
use super::play::PlaySpec;
use super::repository::{check_commit, check_outside_engine, git_file, EngineRef};
use super::templates::{
    cached_sources, fill_names, newer_engine_warning, sort_root_package, starter_manifest,
    GameNames, StarterFiles, StarterRef,
};
use super::{NewGame, NewGameError, WORKSPACE_MANIFEST};
use crate::settings::{save_value, GAMES_DIR};

/// The manifest in every game folder made by the new-game flow.
pub const MANIFEST_FILE: &str = "game.ron";

/// What a game was made from, kept in `engine/games/<game>/game.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameManifest {
    pub name: String,
    pub slug: String,
    pub crate_name: String,
    /// `2026-10-16`.
    pub created: String,
    pub created_by: String,
    /// The roadmap phase the engine was in.
    pub engine_phase: u8,
    /// The starter template's id. Its gameplay code arrives later.
    pub template: String,
    /// Option ids by question id.
    pub answers: BTreeMap<String, Vec<String>>,
    pub description: String,
    /// Every module the game uses.
    pub modules: Vec<String>,
    pub platforms: Vec<String>,
    /// The quality preset players start at.
    pub preset: String,
    /// Every setting value the answers set, saved or waiting.
    pub settings: BTreeMap<String, SettingValue>,
    /// Keys in `settings` the engine does not read yet. They are not in `config/` until it does.
    pub waiting: Vec<String>,
    /// How the studio's Play runs the game beyond its Play flags. Left out when it needs
    /// nothing more.
    #[serde(default, skip_serializing_if = "PlaySpec::is_empty")]
    pub play: PlaySpec,
    /// The engine commit a game in its own repository builds against (MCP-17). Left out for a
    /// game in the engine's workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineRef>,
    /// The starter repository and commit the game's starter code came from (MCP-18). Left out
    /// for a template with no repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_source: Option<StarterRef>,
}

/// A game that was made.
#[derive(Clone, Debug)]
pub struct Created {
    pub plan: Plan,
    pub manifest: GameManifest,
    /// Files written or changed, relative to the project root.
    pub files: Vec<String>,
    /// What the maker should know, such as a starter tested at an older engine commit than the
    /// game builds against.
    pub warnings: Vec<String>,
}

/// The README's first line says the plugin does nothing; it goes once the game has code.
const DOES_NOTHING_YET: &str = " It loads and does nothing else yet.";
/// The README's template section says when starter code arrives, from this text up to and
/// including [`NO_GAMEPLAY_CODE`]; it goes once the game has code.
const STARTER_ARRIVES: &str = " Its starter code arrives with ";
const NO_GAMEPLAY_CODE: &str = " Until then the game has no gameplay code.";
/// The README's design line; it changes once a person marks a design note Decided.
const ALL_OPEN: &str = "The design notes in `docs/` are all Open. Do not invent past them, and do not mark a section Decided; a person does that.";

/// Files a game in its own repository holds beside the game crate's (MCP-17), at its root.
/// A `Cargo.lock` is there too when the engine commit has one.
pub const REPOSITORY_FILES: &[&str] = &[
    "Cargo.toml",
    "rust-toolchain.toml",
    ".cargo/config.toml",
    ".gitignore",
    ".mcp.json",
    "CLAUDE.md",
];

/// The engine's lint settings a repository takes from the pinned commit when it has them
/// (MCP-20), so the determinism lists a starter's `disallowed_methods = "deny"` relies on hold in
/// the game.
pub const LINT_FILES: &[(&str, &str)] = &[
    ("engine/clippy.toml", "clippy.toml"),
    ("engine/rustfmt.toml", "rustfmt.toml"),
];

/// The engine's agent files a repository takes from the pinned commit when it has them: the
/// skill that has agents read the game guide before writing what the engine already has.
pub const AGENT_FILES: &[(&str, &str)] = &[(
    ".claude/skills/make-a-game/SKILL.md",
    ".claude/skills/make-a-game/SKILL.md",
)];

/// The engine's game guide, relative to the repository root, which `CLAUDE.md` names when the
/// pinned commit has it.
pub const GUIDE_FILE: &str = "docs/guide/README.md";

/// The repository's `CLAUDE.md`: where an agent finds the engine's game guide before it writes
/// a system of its own. It names only what the pinned commit has: the guide at that commit when
/// `has_guide` (otherwise the guide on the engine's `main`, read against the pin), and the
/// `make-a-game` skill when `has_skill` (the scaffold copied it).
pub fn claude_md(engine: &EngineRef, has_guide: bool, has_skill: bool) -> String {
    let (git, rev) = (&engine.git, &engine.rev);
    let guide = if has_guide {
        format!("read the engine's game guide at that commit, `{GUIDE_FILE}`, then `docs/what-to-use.md`")
    } else {
        format!(
            "read the engine's game guide, `{GUIDE_FILE}` on the engine's `main` (that commit is older than the guide, so check each call it names against the engine at `{rev}`), then `docs/what-to-use.md` at that commit"
        )
    };
    let skill = if has_skill {
        " The `make-a-game` skill (`.claude/skills/make-a-game/`) has the order of work."
    } else {
        ""
    };
    format!(
        "# Agents\n\nThis game is built on the Eucalyptus engine ({git}), pinned at `{rev}` in `Cargo.toml`. Before writing any UI, input, camera, movement, places, shading, sound, web build or frame-check code of your own, {guide}: the engine has most of these already.{skill}\n\nNever fork or patch an `euc_*` crate. Record what the engine lacks in `docs/engine-improvements.md`, and keep each workaround in one place.\n"
    )
}

/// Where a game's repository installs the engine's MCP server built from its pinned commit,
/// relative to the repository: one folder a commit, under the ignored `.eucalyptus/`.
pub fn mcp_install_dir(rev: &str) -> String {
    format!(".eucalyptus/mcp/{rev}")
}

/// The repository's `.mcp.json` (MCP-20): the engine's server, built from the commit the game
/// pins and installed by the README's command, serving the repository. No credential.
pub fn mcp_json(engine: &EngineRef) -> String {
    // The commit is 40 hex digits (`EngineRef::new`), so nothing needs escaping.
    format!(
        "{{\n  \"mcpServers\": {{\n    \"eucalyptus\": {{\n      \"command\": \"{}/bin/eucalyptus-mcp\",\n      \"args\": [\"serve\", \"--root\", \".\"]\n    }}\n  }}\n}}\n",
        mcp_install_dir(&engine.rev)
    )
}

impl Plan {
    /// The plan's files as [`NewGame::create_repository`] writes them: relative to the
    /// repository, with its workspace files and without the engine's workspace manifest.
    pub fn in_repository(&mut self) {
        let prefix = format!("{}/", self.folder);
        for task in &mut self.tasks {
            task.intent = task.intent.replace(&prefix, "");
            for path in &mut task.write_set {
                if let Some(rest) = path.strip_prefix(&prefix) {
                    *path = rest.to_string();
                }
            }
        }
        self.files.retain(|file| file.path != WORKSPACE_MANIFEST);
        for file in &mut self.files {
            if let Some(rest) = file.path.strip_prefix(&prefix) {
                file.path = rest.to_string();
            }
        }
        if let Some(cargo) = self.files.iter_mut().find(|file| file.path == "Cargo.toml") {
            cargo
                .what
                .push_str(", and the workspace that pins the engine by git");
        }
        let extra = [
            ("rust-toolchain.toml", "The engine's Rust toolchain"),
            (
                ".cargo/config.toml",
                "Fetches the engine with the git command line",
            ),
            (".gitignore", "Leaves out target/"),
            (
                ".mcp.json",
                "Runs the engine's MCP server built from the pinned commit",
            ),
            (
                "CLAUDE.md",
                "Points agents at the engine's game guide at the pinned commit",
            ),
            (
                ".claude/skills/make-a-game/SKILL.md",
                "The engine's game-making skill, when its commit has it",
            ),
            (
                "clippy.toml",
                "The engine's lint lists, when its commit has them",
            ),
            (
                "rustfmt.toml",
                "The engine's format settings, when its commit has them",
            ),
        ];
        for (path, what) in extra {
            self.files.push(super::PlannedFile {
                path: path.into(),
                what: what.into(),
            });
        }
    }
}

/// The new repository's `.gitignore`: build output, and the task board and audit log the
/// engine's tools keep in `.eucalyptus/`.
const GITIGNORE: &str = "/target\n/.eucalyptus/\n";

/// The engine's toolchain and lockfile, relative to the project root, which a new repository
/// starts from.
const TOOLCHAIN_FILE: &str = "engine/rust-toolchain.toml";
const LOCK_FILE: &str = "engine/Cargo.lock";

/// The engine-improvements note every game starts with, as a hand-made game's.
const ENGINE_IMPROVEMENTS: &str = "# Engine improvements

Recommended changes to the shared engine for this game. Add a row only when a later prompt has a real recommendation. Do not invent rows.

| Area | Recommendation | Why | Status |
| --- | --- | --- | --- |

No recommendations yet.

## Details

Each row gets a short section here, headed by its area. There are no rows yet.
";

impl NewGame {
    /// Makes the game `answers` describe: its folder under `engine/games/`, and its entry in the
    /// workspace. Refuses a folder that already exists. Starter tasks are not filed here; the
    /// caller files [`Plan::tasks`] on the board.
    pub fn create(&self, answers: &Answers, author: &str) -> Result<Created, NewGameError> {
        let plan = self.plan(answers)?;
        if plan.blocked.is_some() {
            return Err(NewGameError::Exists(plan.folder));
        }
        let folder = self.root.join(&plan.folder);
        let games = self.root.join(GAMES_DIR);
        fs::create_dir_all(&games).map_err(|err| NewGameError::io(&games, err))?;
        match fs::create_dir(&folder) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                return Err(NewGameError::Exists(plan.folder));
            }
            Err(err) => return Err(NewGameError::io(&folder, err)),
        }
        let starter = self.starter(&plan.template.id)?;
        let mut warnings = Vec::new();
        let starter_files = match &starter {
            Some(starter) => {
                let files = self.starter_files(starter);
                if let Ok(files) = &files {
                    warnings.push(newer_engine_warning(
                        starter,
                        &files.engine,
                        "the engine's working tree",
                    ));
                }
                Some(files)
            }
            None => None,
        };
        let manifest = self.manifest(&plan, author, None, starter.map(|s| s.source));
        let written = starter_files
            .transpose()
            .and_then(|starter| {
                self.write_game(
                    &plan,
                    &manifest,
                    &folder,
                    &plan.folder,
                    &self.lean,
                    starter.as_ref(),
                )
            })
            .and_then(|mut files| {
                add_member(&self.root.join(WORKSPACE_MANIFEST), &plan.slug)?;
                files.push(WORKSPACE_MANIFEST.to_string());
                Ok(files)
            });
        match written {
            Ok(files) => Ok(Created {
                plan,
                manifest,
                files,
                warnings,
            }),
            Err(err) => {
                let _ = fs::remove_dir_all(&folder);
                Err(err)
            }
        }
    }

    /// Makes the game `answers` describe as its own repository in `repository` (MCP-17): the
    /// game crate's files at the root, which is also a workspace whose engine crates come from
    /// `engine` by git, the engine's toolchain and lockfile, and `.cargo/config.toml` with
    /// `git-fetch-with-cli`. Refuses a folder that exists and is not empty. Files are relative
    /// to `repository`. Starter tasks are not filed here.
    pub fn create_repository(
        &self,
        answers: &Answers,
        author: &str,
        repository: &Path,
        engine: &EngineRef,
    ) -> Result<Created, NewGameError> {
        let mut plan = self.plan(answers)?;
        plan.in_repository();
        let shown = repository.display().to_string();
        check_outside_engine(&self.root, repository)?;
        // From the pinned commit, not the working tree: the game starts from what that commit
        // was tested with.
        // The engine commits its lockfile (BUILD-17), so the commit's lock is handed on; a commit
        // from before that has none, and the working tree's is never used.
        check_commit(&self.root, &engine.rev)?;
        let required = |path: &str| {
            git_file(&self.root, &engine.rev, path)?
                .ok_or_else(|| NewGameError::Engine(format!("commit {} has no {path}", engine.rev)))
        };
        let toolchain = required(TOOLCHAIN_FILE)?;
        let engine_manifest = required(WORKSPACE_MANIFEST)?;
        let mut lock = git_file(&self.root, &engine.rev, LOCK_FILE)?;
        let mut lints = Vec::new();
        for (from, to) in LINT_FILES.iter().chain(AGENT_FILES) {
            if let Some(text) = git_file(&self.root, &engine.rev, from)? {
                lints.push((*to, text));
            }
        }
        let has_skill = AGENT_FILES
            .iter()
            .all(|(_, to)| lints.iter().any(|(copied, _)| copied == to));
        let has_guide = git_file(&self.root, &engine.rev, GUIDE_FILE)?.is_some();
        // A template with a repository: the starter is fetched (or read from the cache) before
        // anything is written, and the engine commit is checked against the one it pins. At
        // that commit, from the engine's own repository, the game gets the starter's lock,
        // which its checks ran with.
        let starter = self.starter(&plan.template.id)?;
        let mut warnings = Vec::new();
        let starter_files = match &starter {
            Some(starter) => {
                let files = self.starter_files(starter)?;
                warnings.extend(self.check_starter_engine(starter, &files.engine, engine)?);
                // Its root package is the starter's crate, so the game's names go in too, or
                // the first build would rewrite it and a `--locked` build would fail.
                if engine.rev == files.engine
                    && engine.git == super::ENGINE_GIT
                    && let Some(starter_lock) = &files.lock
                {
                    let names = GameNames::of(&plan);
                    let filled = fill_names(starter_lock, &plan.template.id, &names);
                    lock = Some(sort_root_package(&filled, &plan.crate_name));
                }
                Some(files)
            }
            None => None,
        };
        let has_files = fs::read_dir(repository).is_ok_and(|mut dir| dir.next().is_some());
        if has_files {
            return Err(NewGameError::Exists(shown));
        }
        let made_folder = !repository.exists();
        fs::create_dir_all(repository).map_err(|err| NewGameError::io(repository, err))?;
        let manifest = self.manifest(
            &plan,
            author,
            Some(engine.clone()),
            starter.map(|s| s.source),
        );
        let written = self
            .write_game(
                &plan,
                &manifest,
                repository,
                "",
                &lean_crates(&engine_manifest),
                starter_files.as_ref(),
            )
            .and_then(|mut files| {
                let crate_toml = repository.join("Cargo.toml");
                let crate_toml = fs::read_to_string(&crate_toml)
                    .map_err(|err| NewGameError::io(&crate_toml, err))?;
                // The starter's workspace lines were read before its tables were stripped.
                let (starter_lean, features) = starter_files
                    .as_ref()
                    .and_then(|files| files.files.iter().find(|(path, _)| path == "Cargo.toml"))
                    .map(|(_, text)| {
                        let read = starter_manifest(text);
                        (read.lean, read.features)
                    })
                    .unwrap_or_default();
                let cargo = pin_with(
                    &crate_toml,
                    engine,
                    &engine_manifest,
                    &starter_lean,
                    &features,
                )
                .map_err(NewGameError::Engine)?;
                let extra = vec![
                    ("Cargo.toml", cargo),
                    ("rust-toolchain.toml", toolchain),
                    (".cargo/config.toml", CARGO_CONFIG.to_string()),
                    (".gitignore", GITIGNORE.to_string()),
                    (".mcp.json", mcp_json(engine)),
                    ("CLAUDE.md", claude_md(engine, has_guide, has_skill)),
                ];
                let extra = extra
                    .into_iter()
                    .chain(lints)
                    .chain(lock.map(|lock| ("Cargo.lock", lock)));
                for (relative, text) in extra {
                    let path = repository.join(relative);
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent).map_err(|err| NewGameError::io(parent, err))?;
                    }
                    fs::write(&path, text).map_err(|err| NewGameError::io(&path, err))?;
                    if !files.iter().any(|file| file == relative) {
                        files.push(relative.to_string());
                    }
                }
                Ok(files)
            });
        match written {
            Ok(files) => Ok(Created {
                plan,
                manifest,
                files,
                warnings,
            }),
            Err(err) => {
                if made_folder {
                    let _ = fs::remove_dir_all(repository);
                } else if let Ok(entries) = fs::read_dir(repository) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let _ = if path.is_dir() {
                            fs::remove_dir_all(&path)
                        } else {
                            fs::remove_file(&path)
                        };
                    }
                }
                Err(err)
            }
        }
    }

    fn manifest(
        &self,
        plan: &Plan,
        author: &str,
        engine: Option<EngineRef>,
        template_source: Option<StarterRef>,
    ) -> GameManifest {
        GameManifest {
            name: plan.name.clone(),
            slug: plan.slug.clone(),
            crate_name: plan.crate_name.clone(),
            created: today(),
            created_by: author.to_string(),
            engine_phase: self.data.engine_phase,
            template: plan.template.id.clone(),
            answers: plan.choices.clone(),
            description: plan.description.clone(),
            modules: plan
                .modules
                .iter()
                .map(|module| module.name.clone())
                .collect(),
            platforms: plan.platforms.clone(),
            preset: plan.preset.clone(),
            settings: plan
                .settings
                .iter()
                .map(|setting| (setting.key.clone(), setting.value.clone()))
                .collect(),
            waiting: plan.waiting().map(|setting| setting.key.clone()).collect(),
            play: PlaySpec::default(),
            engine,
            template_source,
        }
    }

    /// Writes everything inside the game's folder, `dir`. Returns the files, each under
    /// `prefix` (the folder relative to the project root, or empty for a repository). `lean` is
    /// [`lean_crates`] of the engine manifest the game builds against. `starter` is the
    /// template's starter, when it has a repository: its files are written with the game's
    /// names, and its manifest without the tables that make it a workspace.
    fn write_game(
        &self,
        plan: &Plan,
        manifest: &GameManifest,
        dir: &Path,
        prefix: &str,
        lean: &[String],
        starter: Option<&StarterFiles>,
    ) -> Result<Vec<String>, NewGameError> {
        let binary = starter.map_or(&[][..], |starter| starter.binary.as_slice());
        let starter = starter.map_or(&[][..], |starter| starter.files.as_slice());
        let under = |relative: &str| {
            if prefix.is_empty() {
                relative.to_string()
            } else {
                format!("{prefix}/{relative}")
            }
        };
        let mut files = Vec::new();
        let mut write = |relative: String, bytes: Vec<u8>| -> Result<(), NewGameError> {
            let path = dir.join(&relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| NewGameError::io(parent, err))?;
            }
            fs::write(&path, bytes).map_err(|err| NewGameError::io(&path, err))?;
            files.push(under(&relative));
            Ok(())
        };
        if starter.is_empty() {
            write("Cargo.toml".into(), cargo_toml(plan, lean).into())?;
            write("src/lib.rs".into(), lib_rs(plan).into())?;
            write("src/main.rs".into(), main_rs(plan).into())?;
        } else {
            let names = GameNames::of(plan);
            for (path, text) in starter {
                if path == "content/.gitkeep" {
                    continue;
                }
                let mut text = fill_names(text, &plan.template.id, &names);
                if path == "Cargo.toml" {
                    text = starter_manifest(&text).text;
                }
                write(path.clone(), text.into())?;
            }
            for (path, bytes) in binary {
                write(path.clone(), bytes.clone())?;
            }
        }
        write("README.md".into(), self.readme(plan, manifest).into())?;
        let questions = if manifest.engine.is_some() {
            format!("{} in the engine repository", super::DATA_FILE)
        } else {
            super::DATA_FILE.to_string()
        };
        let header = format!(
            "{} was made in the new-game flow ({questions}). The studio and the games_* tools read this file.\nSettings the engine reads are saved in config/; `waiting` lists the ones it does not read yet.\n",
            plan.name,
        );
        let body = euc_reflect::to_ron(manifest)
            .map_err(|err| NewGameError::Data(format!("game.ron does not write: {err}")))?;
        write(
            MANIFEST_FILE.into(),
            format!("{}{body}\n", comment(&header)).into(),
        )?;
        write("content/.gitkeep".into(), Vec::new())?;
        for (file, title) in &self.data.design_docs {
            write(
                format!("docs/{file}"),
                self.design_doc(plan, file, title).into(),
            )?;
        }
        write(
            "docs/engine-improvements.md".into(),
            ENGINE_IMPROVEMENTS.into(),
        )?;
        let config = dir.join("config");
        let mut saved = Vec::new();
        for setting in plan.saved() {
            let path = save_value(
                &config,
                &self.catalogue,
                &setting.key,
                Some(setting.value.clone()),
            )
            .map_err(|err| NewGameError::io(&config, err))?;
            let relative = under(&format!(
                "config/{}",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
            ));
            if !saved.contains(&relative) {
                saved.push(relative);
            }
        }
        if saved.is_empty() {
            write("config/.gitkeep".into(), Vec::new())?;
        }
        files.extend(saved);
        Ok(files)
    }

    fn readme(&self, plan: &Plan, manifest: &GameManifest) -> String {
        let starter = plan.template.source.as_ref();
        let mut out = format!(
            "# {}\n\n`{}` is a game plugin with a program, `{}`, that the studio's Play runs.{}\n\nMade with the new-game questions on {}.",
            plan.name,
            plan.crate_name,
            plan.slug,
            if starter.is_some() { "" } else { DOES_NOTHING_YET },
            manifest.created
        );
        if plan.description.is_empty() {
            out.push_str("\n\n");
        } else {
            out.push_str(&format!(
                " What its maker said:\n\n{}\n\n",
                quote(&plan.description)
            ));
        }
        out.push_str("## Answers\n\n");
        for effect in &plan.answers {
            out.push_str(&format!(
                "- {}: {}\n",
                effect.label,
                effect.names.join(", ")
            ));
        }
        match starter {
            Some(source) => out.push_str(&format!(
                "\n## Template\n\n{}: {} The game starts with the template's starter code, copied from {} at commit `{}` with the game's names (`template_source` in `game.ron`). It is the game's own code now: change it as the game needs.\n",
                plan.template.name, plan.template.starter, source.git, source.rev,
            )),
            None => out.push_str(&format!(
                "\n## Template\n\n{}: {}.{STARTER_ARRIVES}{}.{NO_GAMEPLAY_CODE}\n",
                plan.template.name,
                plan.template.starter.trim_end_matches('.'),
                plan.template.arrives
            )),
        }
        out.push_str("\n## Modules\n\n");
        for module in &plan.modules {
            let held = match &module.crate_name {
                Some(name) => format!("`{name}`"),
                None => "no crate yet".to_string(),
            };
            out.push_str(&format!("- {} ({held})\n", module.title));
        }
        out.push_str("\n## Settings\n\n");
        if plan.settings.is_empty() {
            out.push_str("The answers keep the engine's defaults.\n");
        }
        for setting in &plan.settings {
            let place = if setting.live {
                format!("saved in `config/{}.ron`", setting.module)
            } else {
                "waits in `game.ron` until the engine reads it".to_string()
            };
            out.push_str(&format!(
                "- {} (`{}`): {}, {place}\n",
                setting.name, setting.key, setting.shown
            ));
        }
        out.push_str(&format!(
            "\nPlayers start at the {} quality preset.\n\n## Play\n\n{}\n\n## Design\n\n{ALL_OPEN}\n\nFrom {}:\n\n```bash\ncargo test -p {}\ncargo run -p {}\ncargo run -p {} -- --pie --pie-mode simulate\n```\n\nThe second opens the game's window; after `--`, `--size 1280x720` keeps it at that size, `--silent` plays no sound, and `--shot PATH` saves one settled screenshot as a PNG and quits. The third runs the game as Play's Simulate does. Type `step 10`, `resume`, `pause`, `status` or `stop`.\n",
            plan.preset,
            play_text(plan),
            if manifest.engine.is_some() {
                "the repository root"
            } else {
                "`engine/`"
            },
            plan.crate_name,
            plan.crate_name,
            plan.crate_name
        ));
        if let Some(engine) = &manifest.engine {
            out.push_str(&building_text(engine));
        }
        out
    }

    fn design_doc(&self, plan: &Plan, file: &str, title: &str) -> String {
        let mut out = format!("# {title}\n\nStatus: Open\n\nNot written yet.\n");
        match file {
            "00-promise.md" if !plan.description.is_empty() => {
                out.push_str(&format!(
                    "\nWhat its maker said when the game was made:\n\n{}\n",
                    quote(&plan.description)
                ));
            }
            "10-technical.md" => {
                out.push_str(
                    "\nThe modules, platforms, quality preset and settings the game started with are in [`../game.ron`](../game.ron).\n",
                );
            }
            "11-open.md" => {
                out.push_str(
                    "\nThese sections are Open. Do not implement them, and do not mark them Decided:\n\n",
                );
                for (other, _) in &self.data.design_docs {
                    if other != file {
                        out.push_str(&format!("- `{other}`\n"));
                    }
                }
            }
            _ => {}
        }
        out
    }
}

/// Cargo's configuration in a game's repository: fetch the engine with the git command line,
/// so a private engine repository is read with git's own credentials (BUILD-15).
const CARGO_CONFIG: &str =
    "# Fetch the engine with the git command line, so git's own credentials reach it.
[net]
git-fetch-with-cli = true
";

/// The README's Building section for a game in its own repository: BUILD-15's prerequisites.
fn building_text(engine: &EngineRef) -> String {
    format!(
        "\n## Building\n\nThe game builds against the engine at {git}, commit `{rev}`: the `rev` on every engine line of `Cargo.toml`'s `[workspace.dependencies]`, and `engine` in `game.ron`. The game starts from the engine's `engine/Cargo.lock` at that commit, when the commit has one, so it builds with the versions the engine's checks ran; the first build trims it to what the game uses. Commit the `Cargo.lock` the first build writes, so every build of the game uses the same versions. To move to a newer engine, change the `rev` on every line and in `game.ron`, and take the engine's `engine/Cargo.lock` at the new commit, when it has one; do not run a bare `cargo update`. `{guide}` in the engine repository says more.\n\n- Rust: `rust-toolchain.toml` pins the engine's toolchain; rustup installs it on the first build.\n- A C and C++ compiler, and CMake 3.16 or later, which builds libopus. On Debian or Ubuntu also `pkg-config libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev libxkbcommon-x11-0 mesa-vulkan-drivers`; the engine's `CONTRIBUTING.md` lists Windows and macOS.\n- While the engine repository is private, git needs a read-only credential for it, from git's own configuration (`gh auth setup-git`, Git Credential Manager or a credential helper). `.cargo/config.toml` makes Cargo fetch through the git command line so that credential is used. Never write a token into this repository.\n",
        git = engine.git,
        rev = engine.rev,
        guide = "docs/games.md",
    ) + &agents_text(engine)
}

/// The README's Agents section for a game in its own repository (MCP-20): installing the
/// engine's MCP server from the pinned commit, which tools work here, and moving to a new commit.
fn agents_text(engine: &EngineRef) -> String {
    format!(
        "\n## Agents\n\n`.mcp.json` runs the engine's MCP server, `eucalyptus-mcp`, built from the engine commit the game pins, serving this repository. Install it once, and again whenever the `rev` moves:\n\n```sh\ncargo install --locked --git {git} --rev {rev} euc_engine_mcp --bin eucalyptus-mcp --root {dir}\n```\n\nIt goes in `{dir}/`, inside the ignored `.eucalyptus/` folder; on Windows the program is `eucalyptus-mcp.exe` in the same place. When you move to a new engine commit, change the `rev` here and in `.mcp.json` with the others, and install again. The same git credential as the build is used; never write a token into `.mcp.json`.\n\nWhat works against this repository: the settings tools (`settings_list`, `settings_get`, `settings_set`, which save the game's values in `config/` and read the engine's settings as built into the server at that commit), the task board (`tasks_*`, kept in `.eucalyptus/`), and headless sessions. Tools that read the engine's module specs take them from the server's own commit.\n",
        git = engine.git,
        rev = engine.rev,
        dir = mcp_install_dir(&engine.rev),
    )
}

/// A crate manifest re-pinned for a repository of its own (MCP-17, MCP-18): its
/// `{ workspace = true }` dependencies (normal, dev, build and target-specific) come from
/// `engine` by git, and each `<key>.workspace = true` package line is written out from the
/// engine's `[workspace.package]` in `engine_manifest`, the engine's `engine/Cargo.toml`. The
/// licence is left out: the engine's is not the game's. A crate with no `rust-version` gets the
/// engine's after its edition, as the repository builds with the engine's toolchain. The engine
/// crates' lines keep the engine's `default-features = false`. Refuses a `workspace = true`
/// dependency that is not an engine crate (a `path = "crates/..."` line in the engine's
/// `[workspace.dependencies]`).
pub fn pin_manifest(
    crate_toml: &str,
    engine: &EngineRef,
    engine_manifest: &str,
) -> Result<String, String> {
    pin_with(crate_toml, engine, engine_manifest, &[], &[])
}

/// [`pin_manifest`] for a crate from a starter: an engine crate's line also leaves default
/// features out when `starter_lean` names it, and lists the `features` the starter's line did.
fn pin_with(
    crate_toml: &str,
    engine: &EngineRef,
    engine_manifest: &str,
    starter_lean: &[String],
    features: &[(String, String)],
) -> Result<String, String> {
    let engine_crates = engine_crates(engine_manifest);
    let has_rust_version = section_lines(crate_toml, "[package]").any(|line| {
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim().starts_with("rust-version"))
    });
    let mut out = String::new();
    let mut section = String::new();
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: &str| -> Result<(), String> {
        if !engine_crates.iter().any(|known| known == name) {
            return Err(format!(
                "{name} is a workspace dependency but not an engine crate at commit {}",
                engine.rev
            ));
        }
        if !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
        Ok(())
    };
    for line in crate_toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_string();
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let pair = trimmed
            .split_once('=')
            .map(|(key, value)| (key.trim(), value.trim()));
        if section == "[package]"
            && let Some((key, "true")) = pair
            && let Some(field) = key.strip_suffix(".workspace")
        {
            if field == "license" {
                continue;
            }
            let value = workspace_package_value(engine_manifest, field)
                .ok_or_else(|| format!("the engine's [workspace.package] has no {field}"))?;
            out.push_str(&format!("{field} = {value}\n"));
            if field == "edition" && !has_rust_version {
                let version = workspace_package_value(engine_manifest, "rust-version")
                    .ok_or("the engine's [workspace.package] has no rust-version")?;
                out.push_str(&format!("rust-version = {version}\n"));
            }
            continue;
        }
        let table = section.trim_matches(|c| c == '[' || c == ']');
        if let Some((key, value)) = pair {
            let in_deps = table.ends_with("dependencies");
            if in_deps && value.replace(' ', "").contains("workspace=true") {
                add(key)?;
            } else if in_deps
                && let Some(name) = key.strip_suffix(".workspace")
                && value == "true"
            {
                add(name)?;
            } else if key == "workspace"
                && value == "true"
                && let Some((deps, name)) = table.rsplit_once('.')
                && deps.ends_with("dependencies")
            {
                add(name)?;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    names.sort();
    let lean = lean_crates(engine_manifest);
    out.push_str("\n[workspace]\nresolver = \"3\"\n\n# Every engine crate at the same commit.\n[workspace.dependencies]\n");
    for name in &names {
        let mut extra = String::new();
        if lean.contains(name) || starter_lean.contains(name) {
            extra.push_str(", default-features = false");
        }
        if let Some((_, list)) = features.iter().find(|(crate_name, _)| crate_name == name) {
            extra.push_str(&format!(", features = [{list}]"));
        }
        out.push_str(&format!(
            "{name} = {{ git = \"{}\", rev = \"{}\"{extra} }}\n",
            engine.git, engine.rev
        ));
    }
    Ok(out)
}

/// The lines of one table of a manifest.
fn section_lines<'a>(manifest: &'a str, header: &'a str) -> impl Iterator<Item = &'a str> {
    let mut inside = false;
    manifest.lines().filter(move |line| {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
            return false;
        }
        inside
    })
}

/// The engine's own crates: the lines of `[workspace.dependencies]` with a path under
/// `crates/`.
fn engine_crates(manifest: &str) -> Vec<String> {
    section_lines(manifest, "[workspace.dependencies]")
        .filter_map(|line| line.split_once('='))
        .filter(|(_, value)| value.replace(' ', "").contains("path=\"crates/"))
        .map(|(name, _)| name.trim().to_string())
        .collect()
}

/// Engine crates whose line in the engine's `[workspace.dependencies]` sets
/// `default-features = false`. A game's workspace line keeps that, so a member can leave the
/// defaults out as one in the engine's workspace can (KERN-16, AUD-12).
pub fn lean_crates(manifest: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.dependencies]";
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && inside
            && value.replace(' ', "").contains("default-features=false")
        {
            out.push(name.trim().to_string());
        }
    }
    out
}

/// A value in a manifest's `[workspace.package]`, as written: `"2024"` with its quotes.
fn workspace_package_value(manifest: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.package]";
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if inside && name.trim() == key {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// The game crate's manifest: the engine crates its modules need, nothing else. `lean` is
/// [`lean_crates`] of the engine manifest: `euc_client`'s workspace line leaves its defaults
/// out (MCP-18), so a game made without a template crate turns them back on and builds as one
/// made before that did.
pub fn cargo_toml(plan: &Plan, lean: &[String]) -> String {
    let mut out = format!(
        "[package]\nname = \"{}\"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\npublish.workspace = true\n\n[dependencies]\n",
        plan.crate_name
    );
    for name in &plan.crates {
        if name == CLIENT_CRATE && lean.iter().any(|lean| lean == CLIENT_CRATE) {
            out.push_str(&format!(
                "{name} = {{ workspace = true, features = [\"default\"] }}\n"
            ));
        } else {
            out.push_str(&format!("{name} = {{ workspace = true }}\n"));
        }
    }
    // The program Play runs is named after the game's folder, as the playtest workflow expects.
    out.push_str(&format!(
        "\n[[bin]]\nname = \"{}\"\npath = \"src/main.rs\"\n",
        plan.slug
    ));
    out.push_str("\n[lints.rust]\nunsafe_code = \"forbid\"\n");
    out
}

/// The game's plugin: it loads and does nothing yet, like a hand-made game's.
pub fn lib_rs(plan: &Plan) -> String {
    plugin_source(&plan.name, &plan.plugin, &plan.slug)
}

fn plugin_source(name: &str, plugin: &str, slug: &str) -> String {
    format!(
        r#"//! {name} plugin. It loads and does nothing else yet.
//!
//! The design notes are in `docs/`, all Open. The answers it was made with are in `game.ron`.

#![forbid(unsafe_code)]

/// Plugin entry. `build` registers the name and adds no game state.
pub struct {plugin};

impl euc_kernel::EnginePlugin for {plugin} {{
    fn name(&self) -> &'static str {{
        "{slug}"
    }}

    fn build(&self, _app: &mut euc_kernel::App) {{}}
}}

#[cfg(test)]
mod tests {{
    use super::*;
    use euc_kernel::{{App, AppDesc}};

    #[test]
    fn plugin_loads_and_does_nothing() {{
        let mut app = App::new(AppDesc::default()).unwrap();
        app.add_plugin(&{plugin}).unwrap();
        assert_eq!(app.plugins(), &["{slug}"]);
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick().0, 1);
    }}
}}
"#,
    )
}

/// The README's Play section.
fn play_text(plan: &Plan) -> String {
    let two_d = plan
        .settings
        .iter()
        .any(|s| s.key == PIPELINE_KEY && s.value.as_str() == Some(PIPELINE_2D));
    let shows = if plan.template.source.is_some() {
        "the starter's scene"
    } else if two_d {
        "an empty pixel canvas until the game draws its own"
    } else {
        "an empty lit scene until the game draws its own"
    };
    format!(
        "The game's program is `src/main.rs`, `{}`. Run with no flags, it opens the game's window through the engine's game client, `euc_client`, which shows {shows}; Esc closes it. It loads its content through the client's `Content`: from `content/` under cargo, from the cook's `content.mpak` when packaged, or from the package or folder `{}_CONTENT` names. The studio's Play builds it and runs it through the engine's Play adapter, `euc_kernel::pie::PieGame`: Standalone opens the same window, and Simulate runs the plugin's app with no window at a fixed tick, which Play pauses, steps and stops.",
        plan.slug,
        plan.crate_name.to_uppercase()
    )
}

/// The game's program: its window through the engine's game client, and Play's side of the
/// game through the engine's adapter.
pub fn main_rs(plan: &Plan) -> String {
    let two_d = plan
        .settings
        .iter()
        .any(|s| s.key == PIPELINE_KEY && s.value.as_str() == Some(PIPELINE_2D));
    main_source(
        &plan.name,
        &plan.plugin,
        &plan.slug,
        &plan.crate_name,
        two_d,
    )
}

/// The game client, whose workspace line is lean (MCP-18).
const CLIENT_CRATE: &str = "euc_client";

/// The renderer setting that says whether a game is 2D, and its 2D value.
const PIPELINE_KEY: &str = "r.pipeline";
const PIPELINE_2D: &str = "forward2d";

fn main_source(name: &str, plugin: &str, slug: &str, crate_name: &str, two_d: bool) -> String {
    let content_var = format!("{}_CONTENT", crate_name.to_uppercase());
    // A 2D game opens on the pixel canvas with the empty 2D scene; a 3D one on the world
    // features with the empty lit scene.
    let (scene, shows, client) = if two_d {
        (
            "EmptyCanvas",
            "an empty pixel canvas",
            "ClientDesc::new(NAME, PROGRAM).two_d()",
        )
    } else {
        (
            "EmptyScene",
            "an empty lit scene",
            "ClientDesc::new(NAME, PROGRAM)",
        )
    };
    // Names go in constants, so the code is laid out as rustfmt lays it out whatever they are.
    format!(
        r#"//! The game's program. With no flags it opens the game's window through the engine's game
//! client (`euc_client`), which shows {shows} until the game draws its own; Esc
//! closes it. `--size WxH` keeps the window at that size, `--silent` plays no sound, and
//! `--shot PATH` saves one settled screenshot and quits.
//!
//! Its content comes through the client: the cook's `content.mpak` beside a packaged program,
//! `content/` under cargo, or the package or folder named by `{content_var}`.
//!
//! The studio's Play builds it and runs it with `--pie` flags, through the engine's Play adapter
//! (`euc_kernel::pie::PieGame`): Standalone opens the same window, and Simulate runs the plugin's
//! app with no window at its fixed tick, which Play pauses, steps and stops.
//!
//! The kernel boots from the game's settings: `config/runtime-kernel.ron` (its tick rate and
//! workers) with the `Session` settings Play passes layered last.

use std::path::Path;
use std::process::ExitCode;

use euc_client::{{ClientArgs, ClientDesc, {scene}, CLIENT_USAGE}};
use euc_kernel::pie::{{PieArgs, PieGame}};
use euc_kernel::{{App, AppDesc}};

use {crate_name}::{plugin} as Plugin;

/// What people call the game.
const NAME: &str = {name:?};
/// The program's name, which is the game's folder name.
const PROGRAM: &str = "{slug}";
/// The environment variable that names another package or content folder to load.
const CONTENT_VAR: &str = "{content_var}";
/// The game's content folder, which cargo runs load.
const DEV_CONTENT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/content");
/// The game's saved settings, which cargo runs read.
const DEV_CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/config");

/// Opens the game's window and runs it until the player closes it.
fn window(args: &ClientArgs, kernel: AppDesc) -> Result<(), String> {{
    let mut desc = {client};
    desc.kernel = kernel;
    desc.input = {scene}::input();
    desc.content = Some(euc_client::content_source(CONTENT_VAR, DEV_CONTENT));
    // A packaged build loads only content signed with the key it is packed with; run from cargo
    // there is none.
    desc.content_key = euc_client::content_key!();
    args.apply(&mut desc);
    let shot = args.shot.clone();
    euc_client::run(desc, |client| Ok({scene}::new(client)?.with_shot(shot)))
}}

/// The plugin's app, which Play's Simulate steps at its fixed tick.
fn app(desc: AppDesc) -> Result<App, String> {{
    let mut app = App::new(desc).map_err(|e| e.to_string())?;
    app.add_plugin(&Plugin).map_err(|e| e.to_string())?;
    Ok(app)
}}

fn main() -> ExitCode {{
    // The studio's Play passes `--pie` flags; take them out before the window's own.
    let (play, rest) = match PieArgs::take(std::env::args().skip(1)) {{
        Ok(taken) => taken,
        Err(e) => {{
            eprintln!("{{PROGRAM}}: {{e}}");
            return ExitCode::from(2);
        }}
    }};
    let args = match ClientArgs::take(rest) {{
        Ok((args, rest)) if rest.is_empty() => args,
        Ok((_, rest)) => {{
            eprintln!("{{PROGRAM}}: unknown argument {{}}", rest[0]);
            eprintln!("usage: {{PROGRAM}} {{CLIENT_USAGE}}");
            return ExitCode::from(2);
        }}
        Err(e) => {{
            eprintln!("{{PROGRAM}}: {{e}}");
            return ExitCode::from(2);
        }}
    }};
    // The game's kernel settings, with Play's session values last.
    let session = play
        .as_ref()
        .map(|play| play.settings.clone())
        .unwrap_or_default();
    let kernel = match AppDesc::from_game_config(Path::new(DEV_CONFIG), &session) {{
        Ok(kernel) => kernel,
        Err(e) => {{
            eprintln!("{{PROGRAM}}: {{e}}");
            return ExitCode::FAILURE;
        }}
    }};
    let result = match &play {{
        Some(play) => {{
            let game = PieGame::new(NAME, kernel.tick_rate);
            game.run_with_window(play, || window(&args, kernel), |_| app(kernel))
        }}
        None => window(&args, kernel),
    }};
    match result {{
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {{
            eprintln!("{{PROGRAM}}: {{e}}");
            ExitCode::FAILURE
        }}
    }}
}}
"#,
    )
}

/// How far a game made by the new-game flow has grown past what the flow wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameProgress {
    /// `src/` holds more than the plugin and the program the flow wrote.
    pub has_code: bool,
    /// Design notes in `docs/` whose `Status:` line says Decided, by file name.
    pub decided: Vec<String>,
    /// Design notes whose `Status:` line says Open.
    pub open: Vec<String>,
}

/// Reads how far the game in `engine/games/<manifest.slug>/` has grown: whether its `src/`
/// is still the plugin and the program the flow wrote, and which design notes are Decided.
pub fn game_progress(root: &Path, manifest: &GameManifest) -> GameProgress {
    let folder = root.join(GAMES_DIR).join(&manifest.slug);
    let mut sources = Vec::new();
    rust_files(&folder.join("src"), &mut sources);
    if let Some(source) = &manifest.template_source {
        return GameProgress {
            has_code: starter_changed(root, source, manifest, &folder, &sources),
            ..notes_progress(&folder)
        };
    }
    let scaffold = plugin_source(
        &manifest.name,
        &super::plan::plugin_name(&manifest.slug),
        &manifest.slug,
    );
    let program = main_source(
        &manifest.name,
        &super::plan::plugin_name(&manifest.slug),
        &manifest.slug,
        &manifest.crate_name,
        manifest.settings.get(PIPELINE_KEY).and_then(|v| v.as_str()) == Some(PIPELINE_2D),
    );
    let lib = folder.join("src").join("lib.rs");
    let main = folder.join("src").join("main.rs");
    let has_code = sources.iter().any(|path| *path != lib && *path != main)
        || fs::read_to_string(&lib).is_ok_and(|text| text != scaffold)
        || fs::read_to_string(&main).is_ok_and(|text| text != program);
    GameProgress {
        has_code,
        ..notes_progress(&folder)
    }
}

/// Whether a game made from a starter has code of its own: a Rust file in `src/` that the
/// starter does not have, or one that differs from the starter's with the game's names. The
/// starter is read from the cache at the commit the game came from; when that commit is not
/// cached, the game counts as having code, since its starter's is.
fn starter_changed(
    root: &Path,
    source: &StarterRef,
    manifest: &GameManifest,
    folder: &Path,
    sources: &[PathBuf],
) -> bool {
    let Some(files) = cached_sources(root, &manifest.template, source) else {
        return true;
    };
    let names = GameNames {
        name: &manifest.name,
        slug: &manifest.slug,
        crate_name: &manifest.crate_name,
        plugin: super::plan::plugin_name(&manifest.slug),
    };
    let starter: BTreeMap<PathBuf, String> = files
        .iter()
        .filter(|(path, _)| path.starts_with("src/") && path.ends_with(".rs"))
        .map(|(path, text)| {
            (
                folder.join(path),
                fill_names(text, &manifest.template, &names),
            )
        })
        .collect();
    sources.len() != starter.len()
        || sources.iter().any(|path| {
            starter
                .get(path)
                .is_none_or(|text| fs::read_to_string(path).ok().as_ref() != Some(text))
        })
}

/// Which of the game's design notes are Decided and which Open.
fn notes_progress(folder: &Path) -> GameProgress {
    let mut progress = GameProgress::default();
    let mut notes: Vec<(String, String)> = fs::read_dir(folder.join("docs"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let text = fs::read_to_string(entry.path()).ok()?;
            name.ends_with(".md").then_some((name, text))
        })
        .collect();
    notes.sort();
    for (name, text) in notes {
        let status = text
            .lines()
            .take(12)
            .find_map(|line| line.trim().strip_prefix("Status:"))
            .map(str::trim);
        match status {
            Some("Decided") => progress.decided.push(name),
            Some("Open") => progress.open.push(name),
            _ => {}
        }
    }
    progress
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// What the README's template lines the game has outgrown say, in words for a problem report.
/// Empty when none are left.
pub fn outgrown_readme_lines(readme: &str, progress: &GameProgress) -> Vec<&'static str> {
    let mut out = Vec::new();
    if progress.has_code && (readme.contains(DOES_NOTHING_YET) || readme.contains(STARTER_ARRIVES))
    {
        out.push("that the game has no gameplay code");
    }
    if !progress.decided.is_empty() && readme.contains(ALL_OPEN) {
        out.push("that the design notes are all Open");
    }
    out
}

/// `readme` without the template lines the game has outgrown: once it has code, the lines
/// that say the plugin does nothing and when starter code arrives go; once a design note is
/// Decided, the "all Open" line names what is Decided and what is still Open. `None` when
/// nothing changes.
pub fn refreshed_readme(readme: &str, progress: &GameProgress) -> Option<String> {
    let mut text = readme.to_string();
    if progress.has_code {
        text = text.replacen(DOES_NOTHING_YET, "", 1);
        if let Some(start) = text.find(STARTER_ARRIVES) {
            let line_end = text[start..].find('\n').map_or(text.len(), |at| start + at);
            if let Some(at) = text[start..line_end].find(NO_GAMEPLAY_CODE) {
                text.replace_range(start..start + at + NO_GAMEPLAY_CODE.len(), "");
            }
        }
    }
    if !progress.decided.is_empty() {
        text = text.replacen(ALL_OPEN, &design_line(progress), 1);
    }
    (text != readme).then_some(text)
}

fn design_line(progress: &GameProgress) -> String {
    let list = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if progress.open.is_empty() {
        return "Every design note in `docs/` is Decided.".to_string();
    }
    format!(
        "Decided in `docs/`: {}. Still Open: {}. Do not invent past the Open notes, and do not mark one Decided; a person does that.",
        list(&progress.decided),
        list(&progress.open)
    )
}

/// Drops the template lines the game in `engine/games/<game>/` has outgrown from its
/// `README.md` ([`refreshed_readme`]). Returns whether the file changed. A game without a
/// `game.ron` (not made by the flow, as a hand-made game) or without a README is left alone.
pub fn refresh_readme(root: &Path, game: &str) -> Result<bool, NewGameError> {
    let Some(Ok(manifest)) = load_manifest(root, game) else {
        return Ok(false);
    };
    let path = root.join(GAMES_DIR).join(game).join("README.md");
    let Ok(readme) = fs::read_to_string(&path) else {
        return Ok(false);
    };
    let Some(text) = refreshed_readme(&readme, &game_progress(root, &manifest)) else {
        return Ok(false);
    };
    let temp = path.with_extension("md.new");
    fs::write(&temp, text).map_err(|err| NewGameError::io(&temp, err))?;
    fs::rename(&temp, &path).map_err(|err| NewGameError::io(&path, err))?;
    Ok(true)
}

/// Adds `games/<slug>` to the workspace members, after the other games. Does nothing when it
/// is there already.
fn add_member(manifest: &Path, slug: &str) -> Result<(), NewGameError> {
    let text = fs::read_to_string(manifest).map_err(|err| NewGameError::io(manifest, err))?;
    let updated = with_member(&text, slug).map_err(|message| {
        NewGameError::io(
            manifest,
            io::Error::new(io::ErrorKind::InvalidData, message),
        )
    })?;
    if updated == text {
        return Ok(());
    }
    let temp = manifest.with_extension("toml.new");
    fs::write(&temp, updated).map_err(|err| NewGameError::io(&temp, err))?;
    fs::rename(&temp, manifest).map_err(|err| NewGameError::io(manifest, err))
}

/// `manifest` with `"games/<slug>",` in its `members` list.
pub fn with_member(manifest: &str, slug: &str) -> Result<String, String> {
    let entry = format!("\"games/{slug}\"");
    let lines: Vec<&str> = manifest.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim_start().starts_with("members = ["))
        .ok_or("it has no members list")?;
    let end = lines[start..]
        .iter()
        .position(|line| line.trim() == "]")
        .map(|offset| start + offset)
        .ok_or("its members list does not end")?;
    if lines[start..end].iter().any(|line| line.contains(&entry)) {
        return Ok(manifest.to_string());
    }
    let after = lines[start + 1..end]
        .iter()
        .rposition(|line| line.trim_start().starts_with("\"games/"))
        .map_or(end, |offset| start + 1 + offset + 1);
    let mut out: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    out.insert(after, format!("    {entry},"));
    let mut text = out.join("\n");
    if manifest.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

/// Reads `engine/games/<game>/game.ron`. `None` when the game has none, as a hand-made game.
pub fn load_manifest(root: &Path, game: &str) -> Option<Result<GameManifest, String>> {
    let path: PathBuf = root.join(GAMES_DIR).join(game).join(MANIFEST_FILE);
    let text = fs::read_to_string(&path).ok()?;
    Some(euc_reflect::from_ron(&text).map_err(|err| err.to_string()))
}

/// Today's date in UTC: `2026-10-16`.
pub fn today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Each line as a Markdown quote.
fn quote(text: &str) -> String {
    text.lines()
        .map(|line| format!("> {line}").trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Each line as a `//` comment.
fn comment(text: &str) -> String {
    text.lines().map(|line| format!("// {line}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_come_out_right() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_742), (2026, 10, 16));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(today().len(), 10);
    }

    #[test]
    fn members_go_after_the_other_games() {
        let text =
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/first-game\",\n]\n\n[x]\n";
        let added = with_member(text, "rooftop-run").unwrap();
        assert_eq!(
            added,
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/first-game\",\n    \"games/rooftop-run\",\n]\n\n[x]\n"
        );
        assert_eq!(with_member(&added, "rooftop-run").unwrap(), added);
        let no_games = "[workspace]\nmembers = [\n    \"xtask\",\n]\n";
        assert_eq!(
            with_member(no_games, "a").unwrap(),
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/a\",\n]\n"
        );
        assert!(with_member("[package]\n", "a").is_err());
    }
}
