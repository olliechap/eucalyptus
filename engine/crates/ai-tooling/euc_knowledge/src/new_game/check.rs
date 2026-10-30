//! Checks the questions file against the module specs and the settings catalogue.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use euc_reflect::settings::{Catalogue, Problem, Scope, SettingValue, Tier, Values};

use super::data::{
    AnswerOption, NewGameData, Question, QuestionKind, TaskWhen, DATA_FILE, PLACEHOLDERS,
    TASK_KINDS,
};
use super::plan::layer_number;
use super::scaffold::{game_progress, load_manifest, outgrown_readme_lines};
use super::templates::TEMPLATES_DIR;
use crate::modules::ModuleSpec;
use crate::settings::{games, GAMES_DIR};

/// The name problems in the questions file are reported under.
const MODULE: &str = "new-game";

/// The last roadmap phase.
const LAST_PHASE: u8 = 7;

/// Everything wrong with `docs/game-engine/new-game.ron`: a module, key, template or question
/// that does not exist, a value its setting does not accept, a question with no recommended
/// answer, and any combination of answers that can be picked today whose values break a
/// settings rule at some quality preset. Also checks each game's `game.ron` reads.
pub fn check(root: &Path, catalogue: &Catalogue, specs: &[ModuleSpec]) -> Vec<Problem> {
    let mut problems = Problems::default();
    let text = match fs::read_to_string(root.join(DATA_FILE)) {
        Ok(text) => text,
        Err(err) => {
            problems.add(None, format!("{DATA_FILE} does not read: {err}"));
            return problems.0;
        }
    };
    let data = match NewGameData::from_ron(&text) {
        Ok(data) => data,
        Err(err) => {
            problems.add(None, format!("{DATA_FILE} does not read: {err}"));
            return problems.0;
        }
    };
    problems.0.extend(check_data(&data, catalogue, specs));
    for template in &data.templates {
        if let Some(crate_dir) = &template.crate_dir
            && !root
                .join("engine")
                .join(crate_dir)
                .join("Cargo.toml")
                .is_file()
        {
            problems.add(
                Some(format!("templates.{}", template.id)),
                format!("crate_dir: engine/{crate_dir} has no Cargo.toml"),
            );
        }
    }
    for game in games(root) {
        match load_manifest(root, &game) {
            Some(Ok(manifest)) if manifest.slug != game => problems.add(
                Some(game.clone()),
                format!("game.ron says slug \"{}\"", manifest.slug),
            ),
            Some(Err(err)) => problems.add(Some(game), format!("game.ron does not read: {err}")),
            Some(Ok(manifest)) => {
                for problem in manifest.play.problems() {
                    problems.add(Some(game.clone()), format!("game.ron: {problem}"));
                }
                let readme = root.join(GAMES_DIR).join(&game).join("README.md");
                let text = fs::read_to_string(&readme).unwrap_or_default();
                let outgrown = outgrown_readme_lines(&text, &game_progress(root, &manifest));
                if !outgrown.is_empty() {
                    problems.add(
                        Some(game),
                        format!(
                            "README.md still says {}; `new_game::refresh_readme` drops the template's lines",
                            outgrown.join(" and ")
                        ),
                    );
                }
            }
            None => {}
        }
    }
    problems.0
}

/// Everything wrong with the questions in `data`.
pub(super) fn check_data(
    data: &NewGameData,
    catalogue: &Catalogue,
    specs: &[ModuleSpec],
) -> Vec<Problem> {
    let mut problems = Problems::default();
    let names: BTreeSet<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
    check_modules(data, specs, &names, &mut problems);
    check_questions(data, catalogue, &names, &mut problems);
    check_templates(data, catalogue, &names, &mut problems);
    check_tasks(data, &mut problems);
    check_combinations(data, catalogue, &mut problems);
    problems.0
}

#[derive(Default)]
struct Problems(Vec<Problem>);

impl Problems {
    fn add(&mut self, key: Option<String>, message: String) {
        let problem = Problem {
            module: MODULE.into(),
            key,
            message,
        };
        if !self.0.contains(&problem) {
            self.0.push(problem);
        }
    }

    fn at(&mut self, key: impl Into<String>, message: String) {
        self.add(Some(key.into()), message);
    }
}

fn check_modules(
    data: &NewGameData,
    specs: &[ModuleSpec],
    names: &BTreeSet<&str>,
    problems: &mut Problems,
) {
    if !(1..=LAST_PHASE).contains(&data.engine_phase) {
        problems.at(
            "engine_phase",
            format!("{} is not a roadmap phase", data.engine_phase),
        );
    }
    for (list, modules) in [
        ("base_modules", &data.base_modules),
        ("tooling", &data.tooling),
    ] {
        for module in modules {
            if !names.contains(module.as_str()) {
                problems.at(list, format!("no module is called {module}"));
            }
        }
    }
    for module in &data.base_modules {
        if data.tooling.contains(module) {
            problems.at(
                "tooling",
                format!("{module} is in base_modules and tooling"),
            );
        }
    }
    for spec in specs {
        if layer_number(&spec.layer) == 6 && !data.tooling.contains(&spec.name) {
            problems.at(
                "tooling",
                format!("{} is a tooling module (L6), so it belongs here", spec.name),
            );
        }
    }
}

fn check_questions(
    data: &NewGameData,
    catalogue: &Catalogue,
    names: &BTreeSet<&str>,
    problems: &mut Problems,
) {
    let mut ids = BTreeSet::new();
    for question in &data.questions {
        if !ids.insert(question.id.as_str()) {
            problems.at(&question.id, "two questions have this id".into());
        }
        if question.label.trim().is_empty()
            || question.title.trim().is_empty()
            || question.help.trim().is_empty()
        {
            problems.at(
                &question.id,
                "needs a label, a title and a help line".into(),
            );
        }
    }
    let named = data
        .questions
        .iter()
        .filter(|question| question.kind == QuestionKind::Name)
        .count();
    if named != 1 {
        problems.add(None, format!("needs one Name question, has {named}"));
    }
    let steps = data.steps();
    let mut step_ids = BTreeSet::new();
    for step in &steps {
        if !step_ids.insert(step[0].step_id()) {
            problems.at(
                step[0].step_id(),
                "questions on one step must come one after another".into(),
            );
        }
    }
    for (index, question) in data.questions.iter().enumerate() {
        let earlier = &data.questions[..index];
        match question.kind {
            QuestionKind::Name | QuestionKind::Text => {
                if !question.options.is_empty() {
                    problems.at(
                        &question.id,
                        "a Name or Text question has no options".into(),
                    );
                }
            }
            QuestionKind::One | QuestionKind::Many { .. } => {
                if question.options.len() < 2 {
                    problems.at(&question.id, "needs two options or more".into());
                }
            }
        }
        if let QuestionKind::Many { min } = question.kind {
            // An optional question left empty falls back to its recommended picks, so it
            // must not recommend any.
            if min == 0 && question.options.iter().any(|option| option.recommended) {
                problems.at(
                    &question.id,
                    "Many with a min of 0 is optional, so no option may be recommended".into(),
                );
            }
        }
        let mut option_ids = BTreeSet::new();
        for option in &question.options {
            let at = format!("{}.{}", question.id, option.id);
            if !option_ids.insert(option.id.as_str()) {
                problems.at(&at, "two options have this id".into());
            }
            check_option(data, catalogue, names, earlier, option, &at, problems);
        }
    }
}

fn check_option(
    data: &NewGameData,
    catalogue: &Catalogue,
    names: &BTreeSet<&str>,
    earlier: &[Question],
    option: &AnswerOption,
    at: &str,
    problems: &mut Problems,
) {
    if option.id.trim().is_empty() || option.name.trim().is_empty() || option.says.trim().is_empty()
    {
        problems.at(at, "needs an id, a name and a says line".into());
    }
    if let Some(phase) = option.phase
        && !(1..=LAST_PHASE).contains(&phase)
    {
        problems.at(at, format!("phase {phase} is not a roadmap phase"));
    }
    if let Some((question, answer)) = &option.when {
        match earlier.iter().find(|earlier| &earlier.id == question) {
            Some(earlier) if earlier.kind == QuestionKind::One => {
                if earlier.option(answer).is_none() {
                    problems.at(at, format!("when: {question} has no option {answer}"));
                }
            }
            Some(_) => problems.at(at, format!("when: {question} is not a pick-one question")),
            None => problems.at(at, format!("when: {question} is not asked before this")),
        }
    }
    for module in &option.modules {
        if !names.contains(module.as_str()) {
            problems.at(at, format!("no module is called {module}"));
        }
        if data.tooling.contains(module) {
            problems.at(at, format!("{module} is tooling; every game has it"));
        }
    }
    if let Some(template) = &option.template
        && data.template(template).is_none()
    {
        problems.at(at, format!("no template is called {template}"));
    }
    for (key, value) in &option.settings {
        let Some(setting) = catalogue.setting(key) else {
            problems.at(at, format!("no module declares {key}"));
            continue;
        };
        if setting.scope != Scope::Game {
            problems.at(
                at,
                format!(
                    "{key} is a {} setting, not a game one",
                    setting.scope.as_str()
                ),
            );
        }
        if let Err(err) = setting.kind.accept(value) {
            problems.at(at, format!("{key}: {err}"));
        }
    }
}

fn check_templates(
    data: &NewGameData,
    catalogue: &Catalogue,
    names: &BTreeSet<&str>,
    problems: &mut Problems,
) {
    let mut ids = BTreeSet::new();
    for template in &data.templates {
        let at = format!("templates.{}", template.id);
        if let Some(crate_dir) = &template.crate_dir {
            let under = crate_dir
                .strip_prefix(&format!("{TEMPLATES_DIR}/"))
                .is_some_and(|rest| {
                    !rest.is_empty() && !rest.split('/').any(|part| part == ".." || part.is_empty())
                });
            if !under {
                problems.at(
                    &at,
                    format!("crate_dir {crate_dir} is not a folder under {TEMPLATES_DIR}/"),
                );
            }
        }
        for (key, value) in &template.settings {
            match catalogue.setting(key) {
                None => problems.at(&at, format!("sets {key}, which no module declares")),
                Some(setting) => {
                    if let Err(err) = setting.kind.accept(value) {
                        problems.at(&at, format!("sets {key}: {err}"));
                    }
                }
            }
        }
        if !ids.insert(template.id.as_str()) {
            problems.at(&at, "two templates have this id".into());
        }
        if !names.contains(template.module.as_str()) {
            problems.at(&at, format!("no module is called {}", template.module));
        }
        let used = data
            .questions
            .iter()
            .flat_map(|question| &question.options)
            .any(|option| option.template.as_deref() == Some(template.id.as_str()));
        if !used {
            problems.at(&at, "no answer picks it".into());
        }
    }
}

fn check_tasks(data: &NewGameData, problems: &mut Problems) {
    for task in &data.tasks {
        let at = format!("tasks.{}", task.title);
        if !TASK_KINDS.contains(&task.kind.as_str()) {
            problems.at(
                &at,
                format!(
                    "{} is not a task kind; use one of {}",
                    task.kind,
                    TASK_KINDS.join(", ")
                ),
            );
        }
        if let TaskWhen::Answer(question, option) = &task.when {
            let known = data
                .question(question)
                .is_some_and(|question| question.option(option).is_some());
            if !known {
                problems.at(&at, format!("when: {question} has no option {option}"));
            }
        }
        let texts = [&task.title, &task.intent]
            .into_iter()
            .chain(task.write_set.iter());
        for text in texts {
            for word in placeholders(text) {
                if !PLACEHOLDERS.contains(&word.as_str()) {
                    problems.at(&at, format!("{{{word}}} is not filled in"));
                }
            }
        }
    }
}

/// The `{word}`s in `text`.
fn placeholders(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        words.push(after[..end].to_string());
        rest = &after[end + 1..];
    }
    words
}

/// Every set of answers that can be picked today: for each pick-one question, each available
/// offered option; for each pick-many question, each allowed group of them.
pub fn combinations(data: &NewGameData) -> Vec<BTreeMap<String, Vec<String>>> {
    let mut combos = vec![BTreeMap::new()];
    for question in data
        .questions
        .iter()
        .filter(|question| question.is_choice())
    {
        let mut next = Vec::new();
        for chosen in &combos {
            let ids: Vec<String> = data
                .offered(question, chosen)
                .into_iter()
                .filter(|option| data.available(option))
                .map(|option| option.id.clone())
                .collect();
            for picks in picks(question.kind, &ids) {
                let mut chosen = chosen.clone();
                chosen.insert(question.id.clone(), picks);
                next.push(chosen);
            }
        }
        combos = next;
    }
    combos
}

/// The allowed picks among `ids`: each one for One; for Many, every group of at least `min`,
/// or for a long list each one and all of them.
fn picks(kind: QuestionKind, ids: &[String]) -> Vec<Vec<String>> {
    match kind {
        QuestionKind::Many { min } if ids.len() <= 10 => (1u32..(1 << ids.len()))
            .map(|mask| {
                ids.iter()
                    .enumerate()
                    .filter(|(at, _)| mask & (1 << at) != 0)
                    .map(|(_, id)| id.clone())
                    .collect::<Vec<_>>()
            })
            .filter(|group| group.len() >= min)
            .collect(),
        QuestionKind::Many { min } => {
            let mut groups: Vec<Vec<String>> = if min <= 1 {
                ids.iter().map(|id| vec![id.clone()]).collect()
            } else {
                Vec::new()
            };
            groups.push(ids.to_vec());
            groups
        }
        _ => ids.iter().map(|id| vec![id.clone()]).collect(),
    }
}

fn check_combinations(data: &NewGameData, catalogue: &Catalogue, problems: &mut Problems) {
    // Each question's recommended answer, in every situation earlier answers can make.
    let mut prefixes = vec![BTreeMap::new()];
    for question in data
        .questions
        .iter()
        .filter(|question| question.is_choice())
    {
        let mut next = Vec::new();
        for chosen in &prefixes {
            let offered = data.offered(question, chosen);
            let available: Vec<String> = offered
                .iter()
                .filter(|option| data.available(option))
                .map(|option| option.id.clone())
                .collect();
            let recommended = data.recommended(question, chosen);
            let situation = describe(chosen);
            match question.kind {
                QuestionKind::One if recommended.len() != 1 => problems.at(
                    &question.id,
                    format!(
                        "needs one recommended option that can be picked today{situation}, has {}",
                        recommended.len()
                    ),
                ),
                QuestionKind::Many { min } if recommended.len() < min => problems.at(
                    &question.id,
                    format!("needs {min} recommended options or more{situation}"),
                ),
                _ => {}
            }
            if available.is_empty() {
                problems.at(
                    &question.id,
                    format!("has nothing to pick today{situation}"),
                );
            }
            for picks in picks(question.kind, &available) {
                let mut chosen = chosen.clone();
                chosen.insert(question.id.clone(), picks);
                next.push(chosen);
            }
        }
        prefixes = next;
    }

    // Every combination: one template, no clashing values, and no broken rule at any preset.
    let mut seen = BTreeSet::new();
    for chosen in combinations(data) {
        let situation = describe(&chosen);
        let options: Vec<&AnswerOption> = data
            .questions
            .iter()
            .flat_map(|question| {
                chosen
                    .get(&question.id)
                    .into_iter()
                    .flatten()
                    .filter_map(|id| question.option(id))
            })
            .collect();
        let templates: Vec<&str> = options
            .iter()
            .filter_map(|option| option.template.as_deref())
            .collect();
        if templates.len() != 1 {
            problems.at(
                "templates",
                format!(
                    "the answers{situation} pick {} templates; they need to pick one",
                    templates.len()
                ),
            );
        }
        let mut merged: BTreeMap<&str, (&SettingValue, &str)> = BTreeMap::new();
        for option in &options {
            for (key, value) in &option.settings {
                if let Some((other, by)) = merged.get(key.as_str())
                    && *other != value
                {
                    problems.at(
                        key.as_str(),
                        format!("{by} and {} set different values", option.name),
                    );
                }
                merged.insert(key, (value, &option.name));
            }
        }
        // A template's values come after the answers', so an answer that can pick the template
        // must leave them alone.
        for template in templates.iter().filter_map(|id| data.template(id)) {
            for (key, value) in &template.settings {
                if let Some((_, by)) = merged.get(key.as_str()) {
                    problems.at(
                        key.as_str(),
                        format!("{by} and the {} template both set it", template.name),
                    );
                }
                merged.insert(key, (value, &template.name));
            }
        }
        let mut values = Values::new();
        for (key, (value, _)) in &merged {
            if let Some(setting) = catalogue.setting(key)
                && let Ok(value) = setting.kind.accept(value)
            {
                values.set(*key, value);
            }
        }
        if !seen.insert(format!("{values:?}")) {
            continue;
        }
        let presets = std::iter::once(None).chain(Tier::ALL.into_iter().map(Some));
        for preset in presets {
            let resolved = catalogue.resolve(&values, preset);
            for violation in catalogue.violations(&resolved) {
                let at = preset.map_or(String::new(), |tier| {
                    format!(" at the {} preset", tier.as_str())
                });
                problems.at(
                    violation.module.as_str(),
                    format!(
                        "the answers{situation} break a rule{at}: {} but not {}",
                        violation.when, violation.then
                    ),
                );
            }
        }
    }
}

/// ` (dimension 2d, camera fixed_scene)`, or nothing before any answer.
fn describe(chosen: &BTreeMap<String, Vec<String>>) -> String {
    if chosen.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = chosen
        .iter()
        .map(|(question, picks)| format!("{question} {}", picks.join("+")))
        .collect();
    format!(" ({})", parts.join(", "))
}
