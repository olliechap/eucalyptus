//! Answers in, a plan out: the modules, settings, files and tasks a new game gets.

use std::collections::{BTreeMap, BTreeSet};

use euc_reflect::settings::{Setting, SettingValue, Tier, PRESET_KEY};
use serde::{Deserialize, Serialize};

use super::data::{AnswerOption, NewGameData, QuestionKind, TaskWhen, PLATFORMS};
use super::templates::StarterRef;
use super::{NewGame, NewGameError};
use crate::settings::GAMES_DIR;

/// Longest folder name a game gets.
const SLUG_MAX: usize = 40;

/// Crate names a game may not take.
const RESERVED: [&str; 7] = ["std", "core", "alloc", "test", "proc_macro", "xtask", "euc"];

/// What a person or agent answered. Choice questions left out take their recommended answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answers {
    pub name: String,
    pub description: String,
    /// Option ids by question id: one for a pick-one question, one or more for pick-many.
    pub choices: BTreeMap<String, Vec<String>>,
}

impl Answers {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Sets the answer to `question`.
    pub fn choose(mut self, question: &str, options: &[&str]) -> Self {
        self.choices.insert(
            question.to_string(),
            options.iter().map(|id| id.to_string()).collect(),
        );
        self
    }
}

/// Everything Create would do, for the summary and for `games_plan`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub name: String,
    /// The folder name under `engine/games/`: `rooftop-run`.
    pub slug: String,
    /// The Cargo package: `rooftop_run`.
    pub crate_name: String,
    /// The plugin type: `RooftopRunPlugin`.
    pub plugin: String,
    /// `engine/games/rooftop-run`.
    pub folder: String,
    pub description: String,
    /// Every choice question's answer, recommended ones filled in.
    pub choices: BTreeMap<String, Vec<String>>,
    /// What each answer does, in question order.
    pub answers: Vec<AnswerEffect>,
    pub template: PlannedTemplate,
    /// Modules the game uses, by layer.
    pub modules: Vec<PlannedModule>,
    /// Game modules it leaves out, with the phase each arrives.
    pub left_out: Vec<PlannedModule>,
    /// Tools every game gets, such as the studio. No game crate depends on them.
    pub tooling: Vec<PlannedModule>,
    /// Engine crates the game's Cargo.toml depends on.
    pub crates: Vec<String>,
    /// Setting values that differ from the engine's, by module.
    pub settings: Vec<PlannedSetting>,
    /// The quality preset players start at: `medium`.
    pub preset: String,
    /// Platform option ids.
    pub platforms: Vec<String>,
    pub files: Vec<PlannedFile>,
    pub tasks: Vec<PlannedTask>,
    /// Why Create cannot go ahead now, such as a folder that already exists.
    pub blocked: Option<String>,
}

/// One answer and what it does.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AnswerEffect {
    pub question: String,
    /// The question's label: `Camera`.
    pub label: String,
    pub title: String,
    pub chosen: Vec<String>,
    /// The chosen options' names.
    pub names: Vec<String>,
    /// True when the answer was not given and the recommended one was used.
    pub recommended: bool,
    pub modules: Vec<String>,
    pub settings: Vec<String>,
    pub template: Option<String>,
}

impl AnswerEffect {
    /// True when the answer adds no module and sets no setting: it is kept in game.ron.
    pub fn kept_only(&self) -> bool {
        self.modules.is_empty() && self.settings.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedTemplate {
    pub id: String,
    pub name: String,
    pub starter: String,
    /// When its starter code arrives: `gameplay framework v1`.
    pub arrives: String,
    /// The starter repository and commit its code is read from, when it has starter code now
    /// (MCP-18).
    pub source: Option<StarterRef>,
    /// The engine commit that starter pins, which a game from it builds against unless it
    /// names another. `None` when it is not known without fetching the starter.
    pub engine: Option<String>,
    /// Whether the starter's commit is in the cache, so making the game needs no network.
    pub cached: bool,
}

/// A module, as the plan lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedModule {
    pub name: String,
    pub title: String,
    pub group: String,
    pub layer: u8,
    /// The engine crate that holds it, when one is in the workspace.
    pub crate_name: Option<String>,
    pub started: bool,
    /// The roadmap phase the spec first needs it in.
    pub phase: Option<u8>,
    /// Why the game uses it: `Every game`, or the answers that add it. Empty when left out.
    pub because: String,
}

/// A setting value the answers set.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedSetting {
    pub key: String,
    pub name: String,
    pub module: String,
    pub value: SettingValue,
    /// The value as a person reads it: `Forward 2D`.
    pub shown: String,
    /// What the game would have without the answer: the default, or following the preset.
    pub instead: String,
    /// True when the engine reads it, so it is saved in `config/<module>.ron`. Otherwise it
    /// waits in game.ron.
    pub live: bool,
    /// The phase the value arrives in.
    pub phase: u8,
    /// Where it is saved, or `game.ron` while it waits.
    pub file: String,
    /// The answer that sets it.
    pub because: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedFile {
    pub path: String,
    pub what: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlannedTask {
    pub title: String,
    pub kind: String,
    pub intent: String,
    pub write_set: Vec<String>,
}

impl Plan {
    /// Settings saved now.
    pub fn saved(&self) -> impl Iterator<Item = &PlannedSetting> {
        self.settings.iter().filter(|setting| setting.live)
    }

    /// Settings that wait in game.ron until the engine reads them.
    pub fn waiting(&self) -> impl Iterator<Item = &PlannedSetting> {
        self.settings.iter().filter(|setting| !setting.live)
    }

    /// The chosen options' names for `question`, joined: `Windows, Linux`.
    pub fn answer(&self, question: &str) -> String {
        self.answers
            .iter()
            .find(|effect| effect.question == question)
            .map(|effect| effect.names.join(", "))
            .unwrap_or_default()
    }
}

/// The folder name for a game called `name`: lower case, words joined by `-`. A name that
/// starts with a digit gets `game-` in front, so the crate name is valid.
pub fn slug(name: &str) -> Result<String, String> {
    let mut out = String::new();
    for c in name.trim().chars().flat_map(fold_accent) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        return Err("The name needs a letter or a digit.".into());
    }
    if slug.starts_with(|c: char| c.is_ascii_digit()) {
        slug = format!("game-{slug}");
    }
    if slug.len() > SLUG_MAX {
        let cut = &slug[..SLUG_MAX];
        slug = cut
            .rsplit_once('-')
            .map_or(cut, |(head, _)| head)
            .to_string();
    }
    let crate_name = slug.replace('-', "_");
    // `template_` crates are the engine's starter templates (MCP-18).
    if RESERVED.contains(&crate_name.as_str())
        || crate_name.starts_with("euc_")
        || crate_name.starts_with("template_")
    {
        return Err(format!(
            "\"{slug}\" is kept for the engine. Pick another name."
        ));
    }
    Ok(slug)
}

/// `Café` reads as `Cafe`.
fn fold_accent(c: char) -> Vec<char> {
    let plain = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => "a",
        'ç' | 'Ç' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => "i",
        'ñ' | 'Ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => "u",
        'ý' | 'ÿ' | 'Ý' => "y",
        'ß' => "ss",
        'æ' | 'Æ' => "ae",
        'œ' | 'Œ' => "oe",
        _ => return vec![c],
    };
    plain.chars().collect()
}

/// `rooftop-run` gives `RooftopRunPlugin`.
pub fn plugin_name(slug: &str) -> String {
    let mut out = String::new();
    for word in slug.split('-').filter(|word| !word.is_empty()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out.push_str("Plugin");
    out
}

/// The first `P<n>` in a spec's "Phase first needed": `P2 (stub), v1 by P3` gives 2.
pub fn first_phase(text: &str) -> Option<u8> {
    let at = text.find('P')?;
    let digits: String = text[at + 1..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok().or_else(|| first_phase(&text[at + 1..]))
}

/// `L3 World and systems` gives 3.
pub fn layer_number(text: &str) -> u8 {
    text.trim()
        .strip_prefix('L')
        .and_then(|rest| rest.chars().next())
        .and_then(|digit| digit.to_digit(10))
        .map_or(9, |digit| digit as u8)
}

/// Fills `{name}` and the other placeholders.
pub fn fill(text: &str, words: &BTreeMap<&str, String>) -> String {
    let mut out = text.to_string();
    for (key, value) in words {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

/// Option ids by question id.
type Choices = BTreeMap<String, Vec<String>>;

/// Every choice question's answer: the ones given, checked, and the recommended ones for the
/// rest. Also says which were filled in.
pub(super) fn resolve_choices(
    data: &NewGameData,
    answers: &Answers,
) -> Result<(Choices, BTreeSet<String>), NewGameError> {
    let invalid = |question: &str, message: String| NewGameError::Answer {
        question: question.to_string(),
        message,
    };
    for id in answers.choices.keys() {
        match data.question(id) {
            None => {
                let ids: Vec<&str> = data
                    .questions
                    .iter()
                    .filter(|question| question.is_choice())
                    .map(|question| question.id.as_str())
                    .collect();
                return Err(invalid(
                    id,
                    format!("there is no such question; ask one of {}", ids.join(", ")),
                ));
            }
            Some(question) if !question.is_choice() => {
                return Err(invalid(
                    id,
                    format!("{id} is given as its own field, not as a choice"),
                ));
            }
            Some(_) => {}
        }
    }
    let mut chosen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut defaulted = BTreeSet::new();
    for question in data
        .questions
        .iter()
        .filter(|question| question.is_choice())
    {
        let offered = data.offered(question, &chosen);
        let given = answers
            .choices
            .get(&question.id)
            .filter(|given| !given.is_empty());
        let picks: Vec<String> = match given {
            Some(given) => {
                let mut picks: Vec<String> = Vec::new();
                for id in given {
                    let Some(option) = question.option(id) else {
                        let ids: Vec<&str> =
                            offered.iter().map(|option| option.id.as_str()).collect();
                        return Err(invalid(
                            &question.id,
                            format!("\"{id}\" is not an option; pick one of {}", ids.join(", ")),
                        ));
                    };
                    if !offered.iter().any(|offer| offer.id == option.id) {
                        let (other, answer) = option.when.clone().unwrap_or_default();
                        return Err(invalid(
                            &question.id,
                            format!("{} is offered only when {other} is {answer}", option.name),
                        ));
                    }
                    if !data.available(option) {
                        return Err(invalid(
                            &question.id,
                            format!(
                                "{} arrives in phase {}; the engine is in phase {}",
                                option.name,
                                option.phase.unwrap_or_default(),
                                data.engine_phase
                            ),
                        ));
                    }
                    if !picks.contains(id) {
                        picks.push(id.clone());
                    }
                }
                picks
            }
            None => {
                defaulted.insert(question.id.clone());
                data.recommended(question, &chosen)
            }
        };
        match question.kind {
            QuestionKind::One if picks.len() != 1 => {
                return Err(invalid(&question.id, "pick exactly one option".into()));
            }
            QuestionKind::Many { min } if picks.len() < min => {
                return Err(invalid(&question.id, format!("pick at least {min}")));
            }
            _ => {}
        }
        // Options keep the file's order, whatever order they were given in.
        let mut picks = picks;
        picks.sort_by_key(|id| question.options.iter().position(|o| &o.id == id));
        chosen.insert(question.id.clone(), picks);
    }
    Ok((chosen, defaulted))
}

impl NewGame {
    /// What Create would do with `answers`. Nothing is written. A plan with `blocked` set
    /// cannot be created yet.
    pub fn plan(&self, answers: &Answers) -> Result<Plan, NewGameError> {
        let data = &self.data;
        let name: String = answers
            .name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if name.is_empty() {
            return Err(NewGameError::Name("The game needs a name.".into()));
        }
        let slug = slug(&name).map_err(NewGameError::Name)?;
        let crate_name = slug.replace('-', "_");
        let folder = format!("{GAMES_DIR}/{slug}");
        let description: String = answers
            .description
            .trim()
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(2000)
            .collect();
        let (choices, defaulted) = resolve_choices(data, answers)?;

        // Each answer's options, in question order.
        let mut picked: Vec<(&super::data::Question, Vec<&AnswerOption>)> = Vec::new();
        for question in data
            .questions
            .iter()
            .filter(|question| question.is_choice())
        {
            let options = choices
                .get(&question.id)
                .into_iter()
                .flatten()
                .filter_map(|id| question.option(id))
                .collect();
            picked.push((question, options));
        }

        // Modules.
        let mut because: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for module in &data.base_modules {
            because
                .entry(module.clone())
                .or_default()
                .push("Every game".into());
        }
        for (_, options) in &picked {
            for option in options {
                for module in &option.modules {
                    let reasons = because.entry(module.clone()).or_default();
                    if !reasons.iter().any(|reason| reason == "Every game") {
                        reasons.push(option.name.clone());
                    }
                }
            }
        }
        let mut modules = Vec::new();
        let mut left_out = Vec::new();
        let mut tooling = Vec::new();
        for spec in &self.modules {
            let crate_name = spec
                .crates
                .iter()
                .find(|name| self.crates.contains(name))
                .cloned();
            let mut module = PlannedModule {
                name: spec.name.clone(),
                title: spec.title.clone(),
                group: spec.group.clone(),
                layer: layer_number(&spec.layer),
                crate_name,
                started: spec.started(),
                phase: first_phase(&spec.phase),
                because: String::new(),
            };
            if data.tooling.contains(&spec.name) {
                module.because = "Every game".into();
                tooling.push(module);
                continue;
            }
            match because.get(&spec.name) {
                Some(reasons) => {
                    module.because = reasons.join(", ");
                    modules.push(module);
                }
                None => left_out.push(module),
            }
        }
        modules.sort_by(|a, b| (a.layer, &a.group, &a.title).cmp(&(b.layer, &b.group, &b.title)));
        left_out.sort_by(|a, b| (a.phase, a.layer, &a.title).cmp(&(b.phase, b.layer, &b.title)));
        let mut crates: Vec<String> = modules
            .iter()
            .filter(|module| module.layer < 6)
            .filter_map(|module| module.crate_name.clone())
            .collect();
        // Every game's program runs Play through the kernel and opens its window through the
        // game client.
        for name in ["euc_kernel", "euc_client"] {
            if self.crates.iter().any(|known| known == name) {
                crates.push(name.into());
            }
        }
        crates.sort();
        crates.dedup();

        let template_id = picked
            .iter()
            .flat_map(|(_, options)| options)
            .find_map(|option| option.template.clone())
            .ok_or_else(|| NewGameError::Data("no answer picks a template".into()))?;
        let template = data.template(&template_id).ok_or_else(|| {
            NewGameError::Data(format!("template {template_id} is not in the file"))
        })?;

        // Settings. A later answer wins over an earlier one, and the template's values, which
        // its code needs, come after the answers'; the data check keeps them apart.
        let mut wanted: BTreeMap<String, (SettingValue, String)> = BTreeMap::new();
        for (_, options) in &picked {
            for option in options {
                for (key, value) in &option.settings {
                    wanted.insert(key.clone(), (value.clone(), option.name.clone()));
                }
            }
        }
        for (key, value) in &template.settings {
            wanted.insert(
                key.clone(),
                (value.clone(), format!("The {} template", template.name)),
            );
        }
        let preset = wanted
            .get(PRESET_KEY)
            .and_then(|(value, _)| value.as_str())
            .and_then(Tier::parse)
            .or_else(|| self.catalogue.default_tier())
            .unwrap_or(Tier::High);
        let mut settings = Vec::new();
        for (key, (value, reason)) in &wanted {
            let setting = self.catalogue.setting(key).ok_or_else(|| {
                NewGameError::Data(format!("{} sets {key}, which no module declares", reason))
            })?;
            let module = self
                .catalogue
                .owner(key)
                .map(|module| module.module.clone())
                .unwrap_or_default();
            let value = setting
                .kind
                .accept(value)
                .map_err(|err| NewGameError::Data(format!("{reason} sets {key}: {err}")))?;
            if !setting.follows_preset() && same_value(setting, &value, &setting.default) {
                continue;
            }
            let live = setting.live
                && value
                    .as_str()
                    .and_then(|text| setting.kind.choice(text))
                    .is_none_or(|option| setting.option_live(option));
            settings.push(PlannedSetting {
                key: key.clone(),
                name: setting.name.clone(),
                module: module.clone(),
                shown: setting.display(&value),
                instead: instead(setting, preset),
                live,
                phase: setting.phase_of(&value),
                file: if live {
                    format!("{folder}/config/{module}.ron")
                } else {
                    format!("{folder}/game.ron")
                },
                because: reason.clone(),
                value,
            });
        }
        settings.sort_by(|a, b| (&a.module, &a.key).cmp(&(&b.module, &b.key)));

        // What each answer does.
        let answers_done: Vec<AnswerEffect> = picked
            .iter()
            .map(|(question, options)| AnswerEffect {
                question: question.id.clone(),
                label: question.label.clone(),
                title: question.title.clone(),
                chosen: options.iter().map(|option| option.id.clone()).collect(),
                names: options.iter().map(|option| option.name.clone()).collect(),
                recommended: defaulted.contains(&question.id),
                modules: options
                    .iter()
                    .flat_map(|option| option.modules.iter().cloned())
                    .collect(),
                settings: options
                    .iter()
                    .flat_map(|option| option.settings.keys())
                    .filter(|key| settings.iter().any(|planned| &&planned.key == key))
                    .cloned()
                    .collect(),
                template: options.iter().find_map(|option| option.template.clone()),
            })
            .collect();

        let arrives_with = self
            .modules
            .iter()
            .find(|spec| spec.name == template.module)
            .map_or(template.module.clone(), |spec| spec.title.to_lowercase());
        let template = PlannedTemplate {
            id: template.id.clone(),
            name: template.name.clone(),
            starter: template.starter.clone(),
            arrives: format!("{arrives_with} {}", template.version),
            source: None,
            engine: None,
            cached: false,
        };
        // A template with a repository gives the game its starter code. Planning never fetches:
        // the files are listed from the cache when the starter's commit is there, and as its
        // manifest and `src/` when it is not.
        let starter = self.starter(&template_id)?;
        let mut template = template;
        let starter_files: Vec<String> = match &starter {
            Some(starter) => {
                template.source = Some(starter.source.clone());
                template.engine = self.starter_engine(starter);
                template.cached = self.starter_cached(starter);
                if template.cached {
                    let files = self.starter_files(starter)?;
                    let mut paths: Vec<String> =
                        files.files.into_iter().map(|(path, _)| path).collect();
                    paths.extend(files.binary.into_iter().map(|(path, _)| path));
                    paths.sort();
                    paths
                } else {
                    vec!["Cargo.toml".into(), "src/".into()]
                }
            }
            None => Vec::new(),
        };
        let platforms = choices.get(PLATFORMS).cloned().unwrap_or_default();

        // Files.
        let mut files = if starter_files.is_empty() {
            vec![
                PlannedFile {
                    path: format!("{folder}/Cargo.toml"),
                    what: format!(
                        "The game's crate, {crate_name}, on {} engine crates",
                        crates.len()
                    ),
                },
                PlannedFile {
                    path: format!("{folder}/src/lib.rs"),
                    what: format!(
                        "{} plugin. It loads and does nothing yet",
                        plugin_name(&slug)
                    ),
                },
                PlannedFile {
                    path: format!("{folder}/src/main.rs"),
                    what: format!(
                        "The program, {slug}: the game's window with an empty lit scene, and the studio's Play"
                    ),
                },
            ]
        } else {
            starter_files
                .iter()
                .filter(|path| *path != "content/.gitkeep")
                .map(|path| PlannedFile {
                    path: format!("{folder}/{path}"),
                    what: if path == "Cargo.toml" {
                        format!(
                            "The game's crate, {crate_name}, from the {} template",
                            template.name
                        )
                    } else if path.ends_with('/') {
                        format!(
                            "Starter code from the {} template, fetched when the game is made",
                            template.name
                        )
                    } else {
                        format!("Starter code from the {} template", template.name)
                    },
                })
                .collect()
        };
        files.extend([
            PlannedFile {
                path: format!("{folder}/README.md"),
                what: "What the game is, its template and how to test it".into(),
            },
            PlannedFile {
                path: format!("{folder}/game.ron"),
                what:
                    "The answers, modules, platforms, preset and template, for the studio and tools"
                        .into(),
            },
        ]);
        let saved_modules: BTreeSet<&str> = settings
            .iter()
            .filter(|setting| setting.live)
            .map(|setting| setting.module.as_str())
            .collect();
        if saved_modules.is_empty() {
            files.push(PlannedFile {
                path: format!("{folder}/config/.gitkeep"),
                what: "Where the game's settings are saved. None differ yet".into(),
            });
        }
        for module in &saved_modules {
            files.push(PlannedFile {
                path: format!("{folder}/config/{module}.ron"),
                what: format!("{module} settings that differ from the defaults"),
            });
        }
        files.push(PlannedFile {
            path: format!("{folder}/content/.gitkeep"),
            what: "Where the game's assets go".into(),
        });
        for (file, title) in &data.design_docs {
            files.push(PlannedFile {
                path: format!("{folder}/docs/{file}"),
                what: format!("{title}, Status: Open"),
            });
        }
        files.push(PlannedFile {
            path: format!("{folder}/docs/engine-improvements.md"),
            what: "Recommended engine changes. None yet".into(),
        });
        files.push(PlannedFile {
            path: "engine/Cargo.toml".into(),
            what: format!("Adds games/{slug} to the workspace"),
        });

        // Tasks.
        let waiting: Vec<String> = settings
            .iter()
            .filter(|setting| !setting.live)
            .map(|setting| format!("{} ({}) = {}", setting.name, setting.key, setting.shown))
            .collect();
        let mut words = BTreeMap::new();
        words.insert("name", name.clone());
        words.insert("slug", slug.clone());
        words.insert("folder", folder.clone());
        words.insert(
            "description",
            if description.is_empty() {
                "nothing yet, so ask them.".to_string()
            } else {
                format!("\"{}\"", description.replace('\n', " "))
            },
        );
        words.insert("template", template.name.clone());
        words.insert(
            "waiting",
            if waiting.is_empty() {
                "none".to_string()
            } else {
                waiting.join("; ")
            },
        );
        let tasks = data
            .tasks
            .iter()
            .filter(|task| match &task.when {
                TaskWhen::Always => true,
                TaskWhen::Waiting => !waiting.is_empty(),
                TaskWhen::Answer(question, option) => choices
                    .get(question)
                    .is_some_and(|picks| picks.contains(option)),
            })
            .map(|task| PlannedTask {
                title: fill(&task.title, &words),
                kind: task.kind.clone(),
                intent: fill(&task.intent, &words),
                write_set: task
                    .write_set
                    .iter()
                    .map(|path| fill(path, &words))
                    .collect(),
            })
            .collect();

        let blocked = if self.root.join(&folder).exists() {
            Some(format!("{folder} already exists. Pick another name."))
        } else {
            None
        };

        Ok(Plan {
            plugin: plugin_name(&slug),
            name,
            slug,
            crate_name,
            folder,
            description,
            choices,
            answers: answers_done,
            template,
            modules,
            left_out,
            tooling,
            crates,
            settings,
            preset: preset.as_str().to_string(),
            platforms,
            files,
            tasks,
            blocked,
        })
    }
}

/// Numbers compare by value.
fn same_value(setting: &Setting, a: &SettingValue, b: &SettingValue) -> bool {
    match (setting.kind.accept(a), setting.kind.accept(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// What a setting would be without the answer: its value at `preset`, or its default.
fn instead(setting: &Setting, preset: Tier) -> String {
    match setting.preset_value(preset) {
        Some(value) => format!(
            "following the preset: {} at {}",
            setting.display(value),
            preset.label()
        ),
        None => setting.display(&setting.default),
    }
}
