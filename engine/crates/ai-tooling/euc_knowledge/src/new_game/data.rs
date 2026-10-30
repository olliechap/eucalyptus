//! The questions file, `docs/game-engine/new-game.ron`, as data.

use std::collections::BTreeMap;

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

/// Where the questions file lives, relative to the project root.
pub const DATA_FILE: &str = "docs/game-engine/new-game.ron";

/// The question whose answers are the game's platforms, kept in the manifest.
pub const PLATFORMS: &str = "platforms";

/// Everything the new-game flow asks and what each answer does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewGameData {
    /// The roadmap phase the engine is building now. Options from a later phase are greyed out.
    pub engine_phase: u8,
    /// Modules every game uses, whatever the answers.
    pub base_modules: Vec<String>,
    /// Modules that make games rather than ship in them. No game crate depends on them.
    pub tooling: Vec<String>,
    pub questions: Vec<Question>,
    pub templates: Vec<Template>,
    /// The design notes a new game starts with: file name and title.
    pub design_docs: Vec<(String, String)>,
    pub tasks: Vec<TaskTemplate>,
}

/// How a question is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestionKind {
    /// The game's name. The folder and crate are made from it.
    Name,
    /// Pick one option.
    One,
    /// Pick at least `min` options.
    Many { min: usize },
    /// Free text, optional.
    Text,
}

/// One question.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub kind: QuestionKind,
    /// Questions that share a step are asked on one screen. Empty means a step of its own.
    #[serde(default)]
    pub step: Option<String>,
    /// A word or two for the step list and the summary: `Camera`.
    pub label: String,
    pub title: String,
    pub help: String,
    #[serde(default)]
    pub options: Vec<AnswerOption>,
}

impl Question {
    /// The step this question is asked on: its `step`, else its id.
    pub fn step_id(&self) -> &str {
        self.step.as_deref().unwrap_or(&self.id)
    }

    pub fn option(&self, id: &str) -> Option<&AnswerOption> {
        self.options.iter().find(|option| option.id == id)
    }

    /// True for questions answered by picking options.
    pub fn is_choice(&self) -> bool {
        matches!(self.kind, QuestionKind::One | QuestionKind::Many { .. })
    }
}

/// One option of a question, and what choosing it does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnswerOption {
    pub id: String,
    pub name: String,
    /// One line on what choosing it does.
    pub says: String,
    /// The roadmap phase it arrives in, when later than today.
    #[serde(default)]
    pub phase: Option<u8>,
    /// Offered only when this earlier question has this answer.
    #[serde(default)]
    pub when: Option<(String, String)>,
    #[serde(default)]
    pub recommended: bool,
    /// Modules the game uses when this is chosen.
    #[serde(default)]
    pub modules: Vec<String>,
    /// Game setting values this sets, by key.
    #[serde(default)]
    pub settings: BTreeMap<String, SettingValue>,
    /// The starter template this picks.
    #[serde(default)]
    pub template: Option<String>,
}

/// A starter template. One with a `source` has starter code now, copied from its own repository
/// (MCP-18); the others' gameplay code arrives with `module` at `version`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub id: String,
    pub name: String,
    /// What its starter code is, or will be.
    pub starter: String,
    pub module: String,
    pub version: String,
    /// The repository its starter code is read from, when it has some.
    #[serde(default)]
    pub source: Option<TemplateSource>,
    /// Setting values its code needs, by key. They apply after the answers'.
    #[serde(default)]
    pub settings: BTreeMap<String, SettingValue>,
}

/// Where a template's starter code lives: a game-shaped crate in a repository of its own, read at
/// one commit, which pins the engine at another (MCP-18).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateSource {
    /// The starter's repository: an `https` URL with no credential or port.
    pub git: String,
    /// The starter's commit, in full.
    pub rev: String,
    /// The engine commit, in full, that the starter at `rev` pins and was tested at. A game made
    /// from the template is pinned to it unless it names another.
    pub engine: String,
}

/// When a starter task is filed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskWhen {
    #[default]
    Always,
    /// Some answers set values the engine does not read yet.
    Waiting,
    /// This question has this answer.
    Answer(String, String),
}

/// A task filed on the board for every new game, with `{name}` and the like filled in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskTemplate {
    pub title: String,
    /// A task kind, as the board writes it: `doc`, `content`, `feature`.
    pub kind: String,
    #[serde(default)]
    pub when: TaskWhen,
    pub intent: String,
    #[serde(default)]
    pub write_set: Vec<String>,
}

/// The words a task template may fill in.
pub const PLACEHOLDERS: [&str; 6] = [
    "name",
    "slug",
    "folder",
    "description",
    "template",
    "waiting",
];

/// Task kinds the board knows, from the agent-orchestration spec. `euc_agents` reads them.
pub const TASK_KINDS: [&str; 10] = [
    "feature",
    "bug",
    "perf",
    "refactor",
    "test",
    "content",
    "doc",
    "spec_change",
    "interface",
    "revert",
];

impl NewGameData {
    /// Reads the questions file's text.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        euc_reflect::from_ron(text).map_err(|err| err.to_string())
    }

    pub fn question(&self, id: &str) -> Option<&Question> {
        self.questions.iter().find(|question| question.id == id)
    }

    pub fn template(&self, id: &str) -> Option<&Template> {
        self.templates.iter().find(|template| template.id == id)
    }

    /// True when `option` can be picked today.
    pub fn available(&self, option: &AnswerOption) -> bool {
        option.phase.is_none_or(|phase| phase <= self.engine_phase)
    }

    /// The options `question` offers after the answers in `choices`: those without `when`, and
    /// those whose `when` answer was given. Greyed-out options are included.
    pub fn offered<'a>(
        &'a self,
        question: &'a Question,
        choices: &BTreeMap<String, Vec<String>>,
    ) -> Vec<&'a AnswerOption> {
        question
            .options
            .iter()
            .filter(|option| match &option.when {
                None => true,
                Some((other, answer)) => choices
                    .get(other)
                    .is_some_and(|given| given.iter().any(|id| id == answer)),
            })
            .collect()
    }

    /// The recommended answer to `question` after `choices`: the offered options marked
    /// recommended that can be picked today.
    pub fn recommended(
        &self,
        question: &Question,
        choices: &BTreeMap<String, Vec<String>>,
    ) -> Vec<String> {
        self.offered(question, choices)
            .into_iter()
            .filter(|option| option.recommended && self.available(option))
            .map(|option| option.id.clone())
            .collect()
    }

    /// An answer for every choice question: each one given that can still be picked after the
    /// answers before it, else the recommended one. The studio calls this after every click, so
    /// changing 2D to 3D also moves the camera to a 3D one.
    pub fn settle(&self, given: &BTreeMap<String, Vec<String>>) -> BTreeMap<String, Vec<String>> {
        let mut settled = BTreeMap::new();
        for question in self
            .questions
            .iter()
            .filter(|question| question.is_choice())
        {
            let offered = self.offered(question, &settled);
            let mut picks: Vec<String> = given
                .get(&question.id)
                .into_iter()
                .flatten()
                .filter(|id| {
                    offered
                        .iter()
                        .any(|option| &option.id == *id && self.available(option))
                })
                .cloned()
                .collect();
            picks.dedup();
            let enough = match question.kind {
                QuestionKind::One => {
                    picks.truncate(1);
                    picks.len() == 1
                }
                QuestionKind::Many { min } => picks.len() >= min,
                _ => true,
            };
            if !enough {
                picks = self.recommended(question, &settled);
            }
            settled.insert(question.id.clone(), picks);
        }
        settled
    }

    /// The questions grouped by step, in order.
    pub fn steps(&self) -> Vec<Vec<&Question>> {
        let mut steps: Vec<Vec<&Question>> = Vec::new();
        for question in &self.questions {
            match steps.last_mut() {
                Some(step) if step[0].step_id() == question.step_id() => step.push(question),
                _ => steps.push(vec![question]),
            }
        }
        steps
    }
}

/// `"Arrives in phase 3"`-style words for an option that cannot be picked yet.
pub fn arrives(phase: u8) -> String {
    format!("Arrives in phase {phase}")
}
