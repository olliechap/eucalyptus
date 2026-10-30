//! The new-game flow: a few questions, then a game folder whose settings and modules follow
//! the answers.
//!
//! What is asked and what each answer does is data, in `docs/game-engine/new-game.ron`
//! ([`NewGameData`]). [`NewGame::plan`] turns answers into a [`Plan`] without writing
//! anything, and [`NewGame::create`] writes it. The studio and the `games_*` agent tools both
//! call these, so they make the same game. [`check`] checks the file against the module specs
//! and the settings catalogue, and `xtask check-settings` runs it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::settings::Catalogue;

use crate::modules::{load_modules, ModuleSpec};
use crate::settings::load_catalogue;

mod check;
mod data;
mod plan;
pub mod play;
mod repository;
mod scaffold;
mod templates;
#[cfg(test)]
mod tests;

pub use check::{check, combinations};
pub use data::{
    arrives, AnswerOption, NewGameData, Question, QuestionKind, TaskTemplate, TaskWhen, Template,
    TemplateSource, DATA_FILE, PLACEHOLDERS, PLATFORMS, TASK_KINDS,
};
pub use plan::{
    first_phase, layer_number, plugin_name, slug, AnswerEffect, Answers, Plan, PlannedFile,
    PlannedModule, PlannedSetting, PlannedTask, PlannedTemplate,
};
pub use repository::{
    check_outside_engine, default_repository, engine_checkouts, EngineRef, ENGINE_GIT,
};
pub use scaffold::{
    cargo_toml, game_progress, lean_crates, load_manifest, outgrown_readme_lines, pin_manifest,
    refresh_readme, refreshed_readme, today, Created, GameManifest, GameProgress, MANIFEST_FILE,
    REPOSITORY_FILES,
};
pub use templates::{
    fill_template, template_placeholders, Starter, StarterFiles, StarterRef, TEMPLATE_CACHE,
};

/// Why a game could not be planned or made.
#[derive(Debug, thiserror::Error)]
pub enum NewGameError {
    /// The questions file is missing, does not read, or names something that does not exist.
    #[error("{DATA_FILE}: {0}")]
    Data(String),
    /// An answer names a question or option that does not exist or cannot be picked.
    #[error("{question}: {message}")]
    Answer { question: String, message: String },
    /// The name gives no usable folder.
    #[error("{0}")]
    Name(String),
    /// The game's folder is already there.
    #[error("{0} already exists. Pick another name.")]
    Exists(String),
    /// The engine commit or repository a new game's repository would depend on is unusable.
    #[error("engine: {0}")]
    Engine(String),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

impl NewGameError {
    pub(crate) fn io(path: &Path, source: io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// The questions, with what the answers are checked against: the settings catalogue, the
/// module specs and the engine crates in the workspace.
#[derive(Clone, Debug)]
pub struct NewGame {
    pub data: NewGameData,
    pub catalogue: Catalogue,
    pub modules: Vec<ModuleSpec>,
    /// Engine crates in `engine/Cargo.toml`'s `[workspace.dependencies]`.
    pub crates: Vec<String>,
    /// The engine crates whose workspace line there leaves default features out
    /// ([`lean_crates`]).
    pub lean: Vec<String>,
    /// The project root.
    pub root: PathBuf,
    /// Another repository to read the template's starter from than `new-game.ron` names, such
    /// as a `file://` clone or a fork (the `template_git` input).
    pub template_git: Option<String>,
    /// Another starter commit than `new-game.ron` names, such as a branch being tried before
    /// a bump (the `template_rev` input).
    pub template_rev: Option<String>,
}

impl NewGame {
    /// Reads the questions file, the settings catalogue, the module specs and the workspace.
    pub fn load(root: &Path) -> Result<Self, NewGameError> {
        let path = root.join(DATA_FILE);
        let text = fs::read_to_string(&path).map_err(|err| NewGameError::io(&path, err))?;
        let data = NewGameData::from_ron(&text).map_err(NewGameError::Data)?;
        let catalogue = load_catalogue(root)
            .map_err(|err| NewGameError::io(&root.join(crate::MODULES_DIR), err))?
            .catalogue;
        let modules = load_modules(root)
            .map_err(|err| NewGameError::io(&root.join(crate::MODULES_DIR), err))?;
        let manifest = root.join(WORKSPACE_MANIFEST);
        let manifest_text =
            fs::read_to_string(&manifest).map_err(|err| NewGameError::io(&manifest, err))?;
        Ok(Self {
            data,
            catalogue,
            modules,
            crates: workspace_crates(&manifest_text),
            lean: lean_crates(&manifest_text),
            root: root.to_path_buf(),
            template_git: None,
            template_rev: None,
        })
    }

    /// The module spec called `name`.
    pub fn module(&self, name: &str) -> Option<&ModuleSpec> {
        self.modules.iter().find(|spec| spec.name == name)
    }
}

/// The workspace manifest, relative to the project root.
pub const WORKSPACE_MANIFEST: &str = "engine/Cargo.toml";

/// Engine crate names in a workspace manifest's `[workspace.dependencies]`.
pub fn workspace_crates(manifest: &str) -> Vec<String> {
    let mut crates = Vec::new();
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[workspace.dependencies]";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((name, _)) = line.split_once('=') {
            let name = name.trim();
            if name.starts_with("euc_") {
                crates.push(name.to_string());
            }
        }
    }
    crates.sort();
    crates
}
