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
    arrives, check_outside_engine, default_repository, slug, Answers, Created, EngineRef, NewGame,
    NewGameError, QuestionKind, DATA_FILE, ENGINE_GIT,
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

/// Where a new game is written.
///
/// [`EngineRef::current`] is for a checkout people work in: it refuses a commit no
/// remote-tracking branch holds. A caller that already knows the engine commit it was built
/// against, as the studio does from its own pin (and whose engine may be a Cargo git checkout
/// with no remote branches), names it with [`EngineRef::new`] instead, which checks only its form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameTarget {
    /// Its own repository at `path`, depending on `engine` by git (MCP-17). How games are made.
    Repository { path: PathBuf, engine: EngineRef },
    /// `engine/games/<slug>/`, a member of the engine's workspace: for the engine's own tests.
    Workspace,
}

/// Makes the game `answers` describe at `target` and files its starter tasks on the board as
/// `author`.
pub fn create_game(
    root: &Path,
    answers: &Answers,
    author: &str,
    target: &GameTarget,
) -> Result<CreatedGame, NewGameError> {
    let game = NewGame::load(root)?;
    let created = match target {
        GameTarget::Repository { path, engine } => {
            game.create_repository(answers, author, path, engine)?
        }
        GameTarget::Workspace => game.create(answers, author)?,
    };
    // A game in its own repository keeps its tasks on its own board, with paths from its root.
    let store = match target {
        GameTarget::Repository { path, .. } => TaskStore::for_project(path),
        GameTarget::Workspace => TaskStore::for_project(root),
    };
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
        let mut plan = game.plan(&answers).map_err(answer_error)?;
        let repository = self.repository(args, &answers)?;
        let mut engine = Value::Null;
        if let Some(path) = &repository {
            // A game in its own repository is refused by a folder with files in it, a folder in
            // the engine, or an engine commit it could not fetch, as games_create refuses them.
            let has_files = std::fs::read_dir(path).is_ok_and(|mut dir| dir.next().is_some());
            plan.blocked = has_files.then(|| format!("{} already exists.", path.display()));
            let checked = check_outside_engine(&self.root, path)
                .map_err(engine_error)
                .and_then(|()| self.engine(args));
            match checked {
                Ok(found) => engine = json!({ "git": found.git, "rev": found.rev }),
                Err(err) => plan.blocked = Some(err.to_string()),
            }
            plan.in_repository();
        }
        let can_create = plan.blocked.is_none();
        let mut value = serde_json::to_value(&plan)
            .map_err(|err| ToolError::failed(format!("the plan does not serialise: {err}")))?;
        value["repository"] = json!(repository.map(|path| path.display().to_string()));
        value["engine"] = engine;
        value["can_create"] = json!(can_create);
        value["next"] = json!(if can_create {
            "games_create with the same arguments makes this game. Nothing has been written."
        } else {
            "Pick another name: blocked says why this one cannot be made."
        });
        Ok(value)
    }

    /// Where `games_create` writes: the repository `args` names, or a folder named after the
    /// game beside the project, at the engine commit `args` names or the project's own.
    fn target(&self, args: Args<'_>, answers: &Answers) -> Result<GameTarget, ToolError> {
        let Some(path) = self.repository(args, answers)? else {
            return Ok(GameTarget::Workspace);
        };
        check_outside_engine(&self.root, &path).map_err(engine_error)?;
        let engine = self.engine(args)?;
        Ok(GameTarget::Repository { path, engine })
    }

    /// The engine commit `args` names, or the pushed commit the project is on.
    fn engine(&self, args: Args<'_>) -> Result<EngineRef, ToolError> {
        let git = args.str("engine_git").unwrap_or(ENGINE_GIT);
        match args.str("engine_rev") {
            Some(rev) => EngineRef::new(git, rev),
            None => EngineRef::current(&self.root, git),
        }
        .map_err(engine_error)
    }

    /// The repository folder `args` names or its default; `None` for `in_workspace`.
    fn repository(&self, args: Args<'_>, answers: &Answers) -> Result<Option<PathBuf>, ToolError> {
        if args.get("in_workspace").and_then(Value::as_bool) == Some(true) {
            for key in ["repository", "engine_rev", "engine_git"] {
                if args.get(key).is_some() {
                    return Err(ToolError::invalid(
                        format!("/{key}"),
                        "a game in the engine's workspace has no repository or engine commit of its own",
                    ));
                }
            }
            return Ok(None);
        }
        let path = match args.str("repository") {
            Some(path) if Path::new(path).is_absolute() => PathBuf::from(path),
            Some(_) => {
                return Err(ToolError::invalid(
                    "/repository",
                    "expected an absolute path",
                ))
            }
            None => {
                let slug = slug(&answers.name).map_err(|err| ToolError::invalid("/name", err))?;
                default_repository(&self.root, &slug)
            }
        };
        Ok(Some(path))
    }

    fn create(&self, args: Args<'_>, ctx: &CallContext) -> Result<Value, ToolError> {
        self.load()?;
        let answers = answers(args)?;
        let target = self.target(args, &answers)?;
        let made = create_game(&self.root, &answers, &ctx.client, &target).map_err(answer_error)?;
        let plan = &made.created.plan;
        let (folder, engine, next) = match &target {
            GameTarget::Repository { path, engine } => (
                path.display().to_string(),
                json!({ "git": engine.git, "rev": engine.rev }),
                format!(
                    "From {}: git init, then cargo test builds and tests the new crate against the engine commit {}. Its starter tasks are on its own board, in its .eucalyptus/ folder.",
                    path.display(),
                    engine.rev
                ),
            ),
            GameTarget::Workspace => (
                plan.folder.clone(),
                Value::Null,
                format!(
                    "cargo test -p {} builds and tests the new crate. settings_get with game {} reads its values; tasks_list shows its starter tasks.",
                    plan.crate_name, plan.slug
                ),
            ),
        };
        let tasks: Vec<Value> = made
            .tasks
            .iter()
            .map(|task| json!({ "id": task.id, "title": task.title, "kind": task.kind.as_str() }))
            .collect();
        Ok(json!({
            "game": plan.slug,
            "name": plan.name,
            "folder": folder,
            "engine": engine,
            "crate": plan.crate_name,
            "template": plan.template.id,
            "preset": plan.preset,
            "files": made.created.files,
            "saved_settings": plan.saved().map(|s| s.key.clone()).collect::<Vec<_>>(),
            "waiting_settings": plan.waiting().map(|s| s.key.clone()).collect::<Vec<_>>(),
            "tasks": tasks,
            "task_problem": made.task_problem,
            "next": next,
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

/// An unusable engine commit, URL or repository folder, as the tool's input error.
fn engine_error(err: NewGameError) -> ToolError {
    let pointer = match &err {
        NewGameError::Engine(why) if why.starts_with("engine_git") => "/engine_git",
        NewGameError::Engine(why) if why.contains("inside the engine checkout") => "/repository",
        _ => "/engine_rev",
    };
    ToolError::invalid(pointer, err.to_string())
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
    let mut schema = choices_schema();
    let properties = schema["properties"]
        .as_object_mut()
        .expect("an object schema");
    properties.insert("repository".into(), json!({ "type": "string", "description": "Absolute path of the game's new repository: a folder outside the engine checkout that does not exist or is empty. Defaults to a folder named after the game beside the main engine checkout." }));
    properties.insert("engine_rev".into(), json!({ "type": "string", "description": "The full engine commit the game depends on. Defaults to the commit the engine checkout is on, which must be on a remote branch." }));
    properties.insert("engine_git".into(), json!({ "type": "string", "description": "The engine's git URL, without credentials. Defaults to the engine's repository." }));
    properties.insert("in_workspace".into(), json!({ "type": "boolean", "description": "true makes the game under engine/games/ in the engine's workspace instead, as the engine's own tests do." }));
    schema
}

fn choices_schema() -> Value {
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
            .version(2)
            .example("What creating a game would do", serde_json::json!({"name": "Harbour Run"}))
            .input(answer_schema()),
            ToolDesc::new(
                "games_create",
                "Make a new game",
                "Makes the planned game as its own repository: a workspace whose engine crates come by git at one engine commit, the engine's toolchain and lockfile, .cargo/config.toml, the game's plugin crate, game.ron, config/ with the settings the engine reads, docs/ with every design section Open, and its starter tasks on its own board. The engine commit defaults to the checkout's, which must be on a remote branch. Refuses a folder that has files in it or is inside the engine checkout. in_workspace makes it under engine/games/ instead.",
                Permission::AssetWrite,
            )
            .version(2)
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
        for file in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".gitignore",
        ] {
            fs::copy(
                engine_root().join("engine").join(file),
                root.join("engine").join(file),
            )
            .unwrap();
        }
        root
    }

    /// Makes `root` a git repository with everything in it committed, and returns the commit.
    fn commit_all(root: &Path) -> String {
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_string()
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "engine"]);
        git(&["rev-parse", "HEAD"])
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
            "choices": { "dimension": "2d", "camera": "fixed_scene", "platforms": ["linux"] },
            "in_workspace": true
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
        let blocked = call(
            "games_plan",
            json!({ "name": "Tin Roof", "in_workspace": true }),
        )
        .unwrap();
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
    fn games_are_made_as_their_own_repositories() {
        let root = project("repository");
        let rev = commit_all(&root);
        let out = root.with_file_name(format!(
            "{}_out",
            root.file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&out);
        let mut registry = Registry::new(Grants::all());
        registry.register(GamesSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);

        // By default the repository goes beside the project, named after the game, at the
        // project's commit, which must be on a remote branch.
        let plan = call("games_plan", json!({ "name": "Tin Roof" })).unwrap();
        let beside = default_repository(&root, "tin-roof");
        assert_eq!(beside.parent(), root.canonicalize().unwrap().parent());
        assert_eq!(plan["repository"], beside.display().to_string());
        assert_eq!(plan["can_create"], false);
        assert!(
            plan["blocked"]
                .as_str()
                .unwrap()
                .contains("no remote branch"),
            "{plan}"
        );
        let paths: Vec<&str> = plan["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"src/main.rs") && paths.contains(&".cargo/config.toml"));
        assert!(!paths.contains(&"engine/Cargo.toml"), "{paths:?}");

        let repository = out.join("tin-roof");
        let args = json!({
            "name": "Tin Roof",
            "repository": repository.display().to_string(),
            "engine_rev": rev,
        });
        let plan = call("games_plan", args.clone()).unwrap();
        assert_eq!(plan["can_create"], true, "{plan}");
        assert_eq!(plan["engine"]["rev"], rev.as_str());
        let made = call("games_create", args.clone()).unwrap();
        assert_eq!(made["folder"], repository.display().to_string());
        assert_eq!(made["engine"]["rev"], rev.as_str());
        let cargo = fs::read_to_string(repository.join("Cargo.toml")).unwrap();
        assert!(cargo.contains(&format!(
            "euc_kernel = {{ git = \"{ENGINE_GIT}\", rev = \"{rev}\" }}"
        )));
        assert!(repository.join("src/main.rs").is_file());
        assert!(repository.join("rust-toolchain.toml").is_file());
        assert!(!root.join("engine/games/tin-roof").exists());
        let workspace = fs::read_to_string(root.join("engine/Cargo.toml")).unwrap();
        assert!(
            !workspace.contains("tin-roof"),
            "the engine's workspace is untouched"
        );
        assert!(made["next"].as_str().unwrap().contains(rev.as_str()));

        // Its starter tasks are on its own board, and name nothing in the engine.
        assert!(TaskStore::for_project(&root).list().unwrap().is_empty());
        let tasks = TaskStore::for_project(&repository).list().unwrap();
        assert!(tasks.len() >= 3, "{tasks:?}");
        for task in &tasks {
            assert!(!task.intent.contains("engine/"), "{}", task.intent);
            assert!(task
                .meta
                .write_set
                .iter()
                .all(|path| !path.starts_with("engine/")));
        }

        let again = call("games_create", args).unwrap_err();
        assert!(again.to_string().contains("already exists"), "{again}");
        let mut refused = |args: Value| call("games_create", args).unwrap_err().to_string();
        let other = out.join("other").display().to_string();
        let bad =
            refused(json!({ "name": "Other", "repository": "relative/path", "engine_rev": rev }));
        assert!(bad.contains("/repository"), "{bad}");
        let short =
            refused(json!({ "name": "Other", "repository": other, "engine_rev": "abc123" }));
        assert!(short.contains("full commit id"), "{short}");
        let token = refused(
            json!({ "name": "Other", "repository": other, "engine_rev": rev, "engine_git": "HTTPS://user:tok@example.com/e" }),
        );
        assert!(
            token.contains("/engine_git") && token.contains("credential"),
            "{token}"
        );
        let inside = refused(
            json!({ "name": "Other", "repository": root.join("games/other").display().to_string(), "engine_rev": rev }),
        );
        assert!(inside.contains("inside the engine checkout"), "{inside}");
        let mixed = refused(json!({ "name": "Other", "in_workspace": true, "engine_rev": rev }));
        assert!(mixed.contains("/engine_rev"), "{mixed}");
        assert!(!out.join("other").exists() && !root.join("games/other").exists());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&out);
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
