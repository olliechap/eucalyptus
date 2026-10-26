//! `games_*`: the new-game questions, a dry run of what an answer set makes, and making it.
//!
//! The questions and what each answer does are data in `docs/game-engine/new-game.ron`; the
//! logic is [`euc_knowledge::new_game`]. The studio's New game page calls [`create_game`] too,
//! so a game made by an agent and one made in the studio come out the same.

use std::path::{Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_agents::{Task, TaskKind, TaskMeta, TaskStore};
use euc_knowledge::new_game::{
    arrives, Answers, Created, NewGame, NewGameError, QuestionKind, DATA_FILE,
};
use euc_knowledge::settings::games;
use serde_json::{json, Value};

/// Where starter tasks say they came from.
pub const TASK_ORIGIN: &str = "New game";

/// A game that was made, with the starter tasks filed for it.
#[derive(Clone, Debug)]
pub struct CreatedGame {
    pub created: Created,
    pub tasks: Vec<Task>,
    /// Why some starter tasks could not be filed. The game itself was made.
    pub task_problem: Option<String>,
}

/// Makes the game `answers` describe and files its starter tasks on the board as `author`.
pub fn create_game(
    root: &Path,
    answers: &Answers,
    author: &str,
) -> Result<CreatedGame, NewGameError> {
    let created = NewGame::load(root)?.create(answers, author)?;
    let store = TaskStore::for_project(root);
    let mut tasks = Vec::new();
    let mut task_problem = None;
    for planned in &created.plan.tasks {
        let meta = TaskMeta {
            game: created.plan.slug.clone(),
            labels: vec!["starter".into()],
            origin: TASK_ORIGIN.into(),
            write_set: planned.write_set.clone(),
            ..TaskMeta::default()
        };
        let kind = TaskKind::parse(&planned.kind).unwrap_or_default();
        match store.create_with(&planned.title, &planned.intent, kind, author, meta) {
            Ok(task) => tasks.push(task),
            Err(err) => {
                task_problem = Some(format!(
                    "The game was made, but its starter tasks were not all filed: {err}"
                ));
                break;
            }
        }
    }
    Ok(CreatedGame {
        created,
        tasks,
        task_problem,
    })
}

/// The new-game flow for one project.
pub struct GamesSurface {
    root: PathBuf,
}

impl GamesSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn load(&self) -> Result<NewGame, ToolError> {
        NewGame::load(&self.root).map_err(|err| match err {
            NewGameError::Io { .. } => ToolError::not_found(
                DATA_FILE,
                format!(
                    "The server's project root is {}. ({err})",
                    self.root.display()
                ),
            ),
            other => ToolError::failed(other.to_string()),
        })
    }

    fn questions(&self) -> Result<Value, ToolError> {
        let game = self.load()?;
        let data = &game.data;
        let steps: Vec<Value> = data
            .steps()
            .into_iter()
            .map(|step| {
                let questions: Vec<Value> = step
                    .into_iter()
                    .map(|question| {
                        let kind = match question.kind {
                            QuestionKind::Name => json!({ "kind": "name" }),
                            QuestionKind::One => json!({ "kind": "one" }),
                            QuestionKind::Many { min } => json!({ "kind": "many", "min": min }),
                            QuestionKind::Text => json!({ "kind": "text" }),
                        };
                        let options: Vec<Value> = question
                            .options
                            .iter()
                            .map(|option| {
                                let available = data.available(option);
                                json!({
                                    "id": option.id,
                                    "name": option.name,
                                    "says": option.says,
                                    "recommended": option.recommended,
                                    "available": available,
                                    "arrives": (!available)
                                        .then(|| arrives(option.phase.unwrap_or_default())),
                                    "only_when": option.when.as_ref().map(|(question, answer)| {
                                        json!({ "question": question, "answer": answer })
                                    }),
                                })
                            })
                            .collect();
                        let mut row = json!({
                            "id": question.id,
                            "label": question.label,
                            "title": question.title,
                            "help": question.help,
                            "options": options,
                        });
                        if let (Some(row), Value::Object(kind)) = (row.as_object_mut(), kind) {
                            row.extend(kind);
                        }
                        row
                    })
                    .collect();
                json!({ "questions": questions })
            })
            .collect();
        Ok(json!({
            "engine_phase": data.engine_phase,
            "steps": steps,
            "games": games(&self.root),
            "next": "games_plan takes a name and choices ({question id: option id or [ids]}) and shows what games_create would make. Questions left out take the recommended answer. Options with available false cannot be picked yet."
        }))
    }

    fn plan(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let game = self.load()?;
        let answers = answers(args)?;
        let plan = game.plan(&answers).map_err(answer_error)?;
        let can_create = plan.blocked.is_none();
        let mut value = serde_json::to_value(&plan)
            .map_err(|err| ToolError::failed(format!("the plan does not serialise: {err}")))?;
        value["can_create"] = json!(can_create);
        value["next"] = json!(if can_create {
            "games_create with the same arguments makes this game. Nothing has been written."
        } else {
            "Pick another name: blocked says why this one cannot be made."
        });
        Ok(value)
    }

    fn create(&self, args: Args<'_>, ctx: &CallContext) -> Result<Value, ToolError> {
        self.load()?;
        let answers = answers(args)?;
        let made = create_game(&self.root, &answers, &ctx.client).map_err(answer_error)?;
        let plan = &made.created.plan;
        let tasks: Vec<Value> = made
            .tasks
            .iter()
            .map(|task| json!({ "id": task.id, "title": task.title, "kind": task.kind.as_str() }))
            .collect();
        Ok(json!({
            "game": plan.slug,
            "name": plan.name,
            "folder": plan.folder,
            "crate": plan.crate_name,
            "template": plan.template.id,
            "preset": plan.preset,
            "files": made.created.files,
            "saved_settings": plan.saved().map(|s| s.key.clone()).collect::<Vec<_>>(),
            "waiting_settings": plan.waiting().map(|s| s.key.clone()).collect::<Vec<_>>(),
            "tasks": tasks,
            "task_problem": made.task_problem,
            "next": format!(
                "cargo test -p {} builds and tests the new crate. settings_get with game {} reads its values; tasks_list shows its starter tasks.",
                plan.crate_name, plan.slug
            ),
        }))
    }
}

/// Reads `name`, `description` and `choices` from a call.
fn answers(args: Args<'_>) -> Result<Answers, ToolError> {
    let mut answers = Answers {
        name: args.required_str("name")?.to_string(),
        description: args.str("description").unwrap_or("").to_string(),
        ..Answers::default()
    };
    match args.get("choices") {
        None | Some(Value::Null) => {}
        Some(Value::Object(choices)) => {
            for (question, picked) in choices {
                let ids = match picked {
                    Value::String(id) => vec![id.clone()],
                    Value::Array(ids) => ids
                        .iter()
                        .map(|id| id.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| {
                            ToolError::invalid(
                                format!("/choices/{question}"),
                                "expected option ids as strings",
                            )
                        })?,
                    _ => {
                        return Err(ToolError::invalid(
                            format!("/choices/{question}"),
                            "expected an option id or a list of them",
                        ))
                    }
                };
                answers.choices.insert(question.clone(), ids);
            }
        }
        Some(_) => {
            return Err(ToolError::invalid(
                "/choices",
                "expected an object of question id to option id",
            ))
        }
    }
    Ok(answers)
}

fn answer_error(err: NewGameError) -> ToolError {
    match err {
        NewGameError::Answer { question, message } => {
            ToolError::invalid(format!("/choices/{question}"), message)
        }
        NewGameError::Name(message) => ToolError::invalid("/name", message),
        NewGameError::Exists(folder) => ToolError::invalid(
            "/name",
            format!("{folder} already exists. Pick another name; games_create never writes over a game."),
        ),
        other => ToolError::failed(other.to_string()),
    }
}

fn answer_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "description": "The game's name. Its folder and crate are made from it." },
            "description": { "type": "string", "description": "One optional sentence about the game. It goes into the design notes." },
            "choices": {
                "type": "object",
                "description": "Option ids by question id, from games_questions: {\"dimension\": \"2d\", \"platforms\": [\"windows\", \"linux\"]}. Questions left out take the recommended answer.",
                "additionalProperties": {
                    "anyOf": [
                        { "type": "string" },
                        { "type": "array", "items": { "type": "string" } }
                    ]
                }
            }
        },
        "required": ["name"],
        "additionalProperties": false
    })
}

impl AgentSurface for GamesSurface {
    fn namespace(&self) -> &'static str {
        "games"
    }

    fn summary(&self) -> &'static str {
        "Make a new game: the questions, a dry run of what the answers make, and making it with its settings, modules, design notes and starter tasks."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "games_questions",
                "New-game questions",
                "Lists the questions the studio asks when a person makes a new game, step by step, with each option's one-line effect, the recommended answer and the phase of options that cannot be picked yet. Also lists the games already in the project.",
                Permission::CatalogueRead,
            )
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "games_plan",
                "Plan a new game",
                "A dry run: the modules a game would use and leave out, the setting values that differ from the engine's defaults, its quality preset, platforms, template, files and starter tasks. Writes nothing.",
                Permission::CatalogueRead,
            )
            .example("What creating a game would do", serde_json::json!({"name": "Harbour Run"}))
            .input(answer_schema()),
            ToolDesc::new(
                "games_create",
                "Make a new game",
                "Makes the planned game: engine/games/<slug>/ as a plugin crate in the workspace, game.ron, config/ with the settings the engine reads, docs/ with every design section Open, and its starter tasks on the board. Refuses a folder that already exists.",
                Permission::AssetWrite,
            )
            .example("A new game", serde_json::json!({"name": "Harbour Run"}))
            .input(answer_schema()),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "games_questions" => self.questions()?,
            "games_plan" => self.plan(args)?,
            "games_create" => self.create(args, ctx)?,
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use euc_agent_surface::{Grants, Registry};
    use euc_knowledge::new_game::TASK_KINDS;

    fn engine_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    /// The specs, the questions file and the workspace manifest, in a temporary project.
    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_games_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        copy_dir(
            &engine_root().join("docs/game-engine"),
            &root.join("docs/game-engine"),
        );
        fs::create_dir_all(root.join("engine/games")).unwrap();
        fs::copy(
            engine_root().join("engine/Cargo.toml"),
            root.join("engine/Cargo.toml"),
        )
        .unwrap();
        root
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            if path.is_dir() {
                copy_dir(&path, &target);
            } else {
                fs::copy(&path, &target).unwrap();
            }
        }
    }

    #[test]
    fn task_kinds_match_the_board() {
        for kind in TASK_KINDS {
            assert!(TaskKind::parse(kind).is_some(), "{kind}");
        }
        assert_eq!(TASK_KINDS.len(), TaskKind::ALL.len());
    }

    #[test]
    fn agents_ask_plan_and_make_a_game() {
        let root = project("make");
        let mut registry = Registry::new(Grants::all());
        registry.register(GamesSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);

        let asked = call("games_questions", json!({})).unwrap();
        assert_eq!(asked["engine_phase"], 2);
        assert_eq!(asked["steps"][0]["questions"][0]["id"], "name");
        let players = &asked["steps"][3]["questions"][0];
        assert_eq!(players["id"], "players");
        let online = players["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|option| option["id"] == "online")
            .unwrap();
        assert_eq!(online["available"], false);
        assert_eq!(online["arrives"], "Arrives in phase 3");

        let args = json!({
            "name": "Tin Roof",
            "description": "Rain on a tin roof, played as a rhythm game.",
            "choices": { "dimension": "2d", "camera": "fixed_scene", "platforms": ["linux"] }
        });
        let plan = call("games_plan", args.clone()).unwrap();
        assert_eq!(plan["slug"], "tin-roof");
        assert_eq!(plan["can_create"], true);
        assert_eq!(plan["template"]["id"], "2d_fixed");
        assert_eq!(plan["platforms"], json!(["linux"]));
        assert!(
            !root.join("engine/games/tin-roof").exists(),
            "a plan writes nothing"
        );

        let made = call("games_create", args.clone()).unwrap();
        assert_eq!(made["game"], "tin-roof");
        assert!(root.join("engine/games/tin-roof/game.ron").is_file());
        assert!(root.join("engine/games/tin-roof/src/lib.rs").is_file());
        assert!(root.join("engine/games/tin-roof/src/main.rs").is_file());
        let tasks = TaskStore::for_project(&root).list().unwrap();
        assert!(tasks.len() >= 3, "{tasks:?}");
        assert!(tasks.iter().all(|task| task.meta.game == "tin-roof"));
        assert!(tasks.iter().all(|task| task.created_by == "claude-code"));
        assert!(tasks.iter().any(|task| task.kind == TaskKind::Doc));
        assert!(made["task_problem"].is_null());

        let again = call("games_create", args).unwrap_err();
        assert!(again.to_string().contains("already exists"), "{again}");
        let blocked = call("games_plan", json!({ "name": "Tin Roof" })).unwrap();
        assert_eq!(blocked["can_create"], false);

        let wrong = call(
            "games_plan",
            json!({ "name": "B", "choices": { "players": "persistent" } }),
        )
        .unwrap_err();
        assert!(wrong.to_string().contains("/choices/players"), "{wrong}");
        assert!(wrong.to_string().contains("phase 7"), "{wrong}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn making_a_game_needs_write_permission() {
        let root = project("read_only");
        let mut registry = Registry::new(Grants::read_only());
        registry.register(GamesSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        assert!(registry
            .call("games_plan", &json!({ "name": "C" }), &ctx)
            .is_ok());
        let denied = registry
            .call("games_create", &json!({ "name": "C" }), &ctx)
            .unwrap_err();
        assert_eq!(denied.code(), "permission_denied");
        assert!(!root.join("engine/games/c").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
