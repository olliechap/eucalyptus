use std::fs;
use std::path::{Path, PathBuf};

use euc_reflect::settings::SettingValue;

use super::check::check_data;
use super::*;

fn engine_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

fn new_game() -> NewGame {
    NewGame::load(&engine_root()).unwrap()
}

fn module_names(modules: &[PlannedModule]) -> Vec<&str> {
    modules.iter().map(|module| module.name.as_str()).collect()
}

fn setting<'a>(plan: &'a Plan, key: &str) -> Option<&'a PlannedSetting> {
    plan.settings.iter().find(|setting| setting.key == key)
}

#[test]
fn the_questions_file_is_sound() {
    let game = new_game();
    let problems = check_data(&game.data, &game.catalogue, &game.modules);
    let listed: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert!(problems.is_empty(), "{}", listed.join("\n"));
    let steps = game.data.steps();
    let firsts: Vec<&str> = steps.iter().map(|step| step[0].step_id()).collect();
    assert_eq!(
        firsts,
        [
            "name",
            "dimension",
            "camera",
            "players",
            "world",
            "systems",
            "machines",
            "description"
        ]
    );
    assert!(combinations(&game.data).len() > 100);
}

#[test]
fn optional_systems_add_their_modules() {
    let game = new_game();
    let none = game.plan(&Answers::new("Quiet Game")).unwrap();
    assert!(none.choices["systems"].is_empty());
    assert!(!module_names(&none.modules).contains(&"time-weather"));
    let plan = game
        .plan(&Answers::new("Sky Pool Drop").choose("systems", &["wind", "crowds", "cutscenes"]))
        .unwrap();
    let used = module_names(&plan.modules);
    for module in [
        "time-weather",
        "navigation",
        "behavior",
        "narrative-cinematics",
    ] {
        assert!(used.contains(&module), "{module} in {used:?}");
    }
    for name in ["euc_weather", "euc_nav", "euc_behavior", "euc_narrative"] {
        assert!(plan.crates.contains(&name.to_string()), "{name}");
    }
}

#[test]
fn recommended_answers_make_a_third_person_3d_game() {
    let game = new_game();
    let plan = game.plan(&Answers::new("  Sky Pool Drop ")).unwrap();
    assert_eq!(plan.name, "Sky Pool Drop");
    assert_eq!(plan.slug, "sky-pool-drop");
    assert_eq!(plan.crate_name, "sky_pool_drop");
    assert_eq!(plan.plugin, "SkyPoolDropPlugin");
    assert_eq!(plan.folder, "engine/games/sky-pool-drop");
    assert_eq!(plan.choices["dimension"], ["3d"]);
    assert_eq!(plan.choices["camera"], ["third_person"]);
    assert_eq!(plan.choices["platforms"], ["windows", "linux", "macos"]);
    assert!(plan.answers.iter().all(|effect| effect.recommended));
    assert_eq!(plan.template.id, "3d_third_person");
    assert_eq!(plan.preset, "medium");
    assert_eq!(plan.platforms, ["windows", "linux", "macos"]);
    let used = module_names(&plan.modules);
    for module in [
        "runtime-kernel",
        "geometry",
        "character-rendering",
        "lighting-gi",
    ] {
        assert!(used.contains(&module), "{module} in {used:?}");
    }
    assert!(!used.contains(&"transport"));
    assert!(!used.contains(&"engine-mcp"));
    let transport = plan
        .left_out
        .iter()
        .find(|m| m.name == "transport")
        .unwrap();
    assert_eq!(transport.phase, Some(3));
    assert!(module_names(&plan.tooling).contains(&"engine-mcp"));
    assert!(plan.crates.contains(&"euc_kernel".to_string()));
    assert!(plan.crates.contains(&"euc_client".to_string()));
    assert!(plan.crates.contains(&"euc_char_render".to_string()));
    assert!(!plan
        .crates
        .iter()
        .any(|name| name == "euc_engine_mcp" || name == "euc_verify"));
    let preset = setting(&plan, "settings.preset").unwrap();
    assert_eq!(preset.value, SettingValue::Text("medium".into()));
    assert!(preset.live, "player settings reads the preset");
    assert_eq!(
        preset.file,
        "engine/games/sky-pool-drop/config/player-settings.ron"
    );
    // Create is blocked exactly when the game's folder already exists, as Sky Pool Drop's
    // does while it is in this repository.
    if engine_root().join(&plan.folder).exists() {
        assert!(plan
            .blocked
            .as_deref()
            .is_some_and(|why| why.contains("sky-pool-drop")));
    } else {
        assert_eq!(plan.blocked, None);
    }
    let titles: Vec<&str> = plan.tasks.iter().map(|task| task.title.as_str()).collect();
    assert!(titles.contains(&"Write the promise for Sky Pool Drop"));
    assert!(titles.contains(&"Greybox the first scene of Sky Pool Drop"));
    let promise = &plan.tasks[0];
    assert!(promise
        .intent
        .contains("engine/games/sky-pool-drop/docs/00-promise.md"));
    assert!(promise.intent.contains("nothing yet"));
    assert!(plan.tasks.iter().all(|task| !task.intent.contains('{')));
    let paths: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
    assert!(paths.contains(&"engine/games/sky-pool-drop/Cargo.toml"));
    assert!(paths.contains(&"engine/games/sky-pool-drop/src/main.rs"));
    assert!(paths.contains(&"engine/games/sky-pool-drop/docs/11-open.md"));
    assert!(paths.contains(&"engine/Cargo.toml"));
}

#[test]
fn a_2d_laptop_game_sets_the_2d_pipeline_and_the_low_preset() {
    let game = new_game();
    let answers = Answers {
        name: "Paper Boats".into(),
        description: "Fold boats and race them down the gutter.".into(),
        ..Answers::default()
    }
    .choose("dimension", &["2d"])
    .choose("camera", &["side_scrolling"])
    .choose("target", &["laptops"])
    .choose("platforms", &["linux", "windows"]);
    let plan = game.plan(&answers).unwrap();
    assert_eq!(plan.template.id, "2d_side");
    assert_eq!(plan.preset, "low");
    assert_eq!(
        plan.platforms,
        ["windows", "linux"],
        "kept in the file's order"
    );
    assert_eq!(
        setting(&plan, "r.pipeline").unwrap().value,
        SettingValue::Text("forward2d".into())
    );
    assert!(setting(&plan, "snd.propagation").is_some());
    // A 2D game's program opens the pixel canvas, not the 3D starter scene.
    let program = super::scaffold::main_rs(&plan);
    assert!(
        program.contains("ClientDesc::new(NAME, PROGRAM).two_d()"),
        "{program}"
    );
    assert!(program.contains("EmptyCanvas::new(client)"));
    assert!(!program.contains("EmptyScene"));
    let used = module_names(&plan.modules);
    assert!(!used.contains(&"geometry"));
    assert!(!used.contains(&"character-rendering"));
    assert!(used.contains(&"vfx"));
    let dimension = plan
        .answers
        .iter()
        .find(|a| a.question == "dimension")
        .unwrap();
    assert!(!dimension.recommended);
    assert!(dimension.settings.contains(&"r.pipeline".to_string()));
    assert!(plan.tasks[0]
        .intent
        .contains("\"Fold boats and race them down the gutter.\""));
    let greybox = plan
        .tasks
        .iter()
        .find(|t| t.title.starts_with("Greybox"))
        .unwrap();
    assert!(greybox.intent.contains("side-on"), "{}", greybox.intent);
    assert_eq!(plan.answer("platforms"), "Windows, Linux");
}

#[test]
fn several_levels_for_gaming_pcs_use_the_high_preset() {
    let game = new_game();
    let answers = Answers::new("Night Kerb")
        .choose("camera", &["first_person"])
        .choose("players", &["local"])
        .choose("world", &["levels"])
        .choose("target", &["gaming"])
        .choose("platforms", &["windows"]);
    let plan = game.plan(&answers).unwrap();
    assert_eq!(plan.template.id, "3d_first_person");
    assert_eq!(plan.preset, "high");
    let players = plan
        .answers
        .iter()
        .find(|a| a.question == "players")
        .unwrap();
    assert!(players.kept_only(), "no setting holds the player count yet");
}

#[test]
fn bad_answers_say_what_is_wrong() {
    let game = new_game();
    let err = |answers: Answers| game.plan(&answers).unwrap_err().to_string();
    assert!(err(Answers::new("")).contains("needs a name"));
    assert!(err(Answers::new("!!!")).contains("letter or a digit"));
    assert!(err(Answers::new("euc tools")).contains("kept for the engine"));
    assert!(err(Answers::new("A").choose("colour", &["red"])).contains("no such question"));
    assert!(err(Answers::new("A").choose("camera", &["sideways"])).contains("not an option"));
    let wrong_camera = Answers::new("A")
        .choose("dimension", &["2d"])
        .choose("camera", &["third_person"]);
    assert!(err(wrong_camera).contains("offered only when dimension is 3d"));
    let online = err(Answers::new("A").choose("players", &["online"]));
    assert!(online.contains("arrives in phase 3"), "{online}");
    let two = err(Answers::new("A").choose("dimension", &["2d", "3d"]));
    assert!(two.contains("pick exactly one"), "{two}");
}

#[test]
fn names_make_folders() {
    assert_eq!(slug("Sky Pool Drop").unwrap(), "sky-pool-drop");
    assert_eq!(slug("Café Ölé!").unwrap(), "cafe-ole");
    assert_eq!(slug("1942: Again").unwrap(), "game-1942-again");
    assert_eq!(slug("  --Two  Up--  ").unwrap(), "two-up");
    let long = slug("The Quite Extraordinarily Long Name Of A Small Game").unwrap();
    assert!(long.len() <= 40 && !long.ends_with('-'), "{long}");
    assert!(slug("std").is_err());
    assert!(slug("Euc Kernel").is_err());
    assert_eq!(plugin_name("game-1942-again"), "Game1942AgainPlugin");
    assert_eq!(first_phase("P2 (stub), v1 by P3"), Some(2));
    assert_eq!(first_phase("Phase P4 (v1)"), Some(4));
    assert_eq!(layer_number("L3 World and systems"), 3);
}

#[test]
fn the_check_finds_mistakes() {
    let game = new_game();
    let mut data = game.data.clone();
    let question = data
        .questions
        .iter_mut()
        .find(|q| q.id == "dimension")
        .unwrap();
    let option = question.options.iter_mut().find(|o| o.id == "2d").unwrap();
    option.modules.push("hover-boards".into());
    option
        .settings
        .insert("r.pipeline".into(), SettingValue::Text("sideways".into()));
    option
        .settings
        .insert("no.such_key".into(), SettingValue::Bool(true));
    option.recommended = true;
    option.template = Some("2d_side".into());
    data.tasks[0].intent.push_str(" {mood}");
    data.tasks[0].kind = "chore".into();
    data.base_modules.push("engine-mcp".into());
    let problems: Vec<String> = check_data(&data, &game.catalogue, &game.modules)
        .iter()
        .map(ToString::to_string)
        .collect();
    let has = |text: &str| problems.iter().any(|problem| problem.contains(text));
    assert!(has("no module is called hover-boards"), "{problems:#?}");
    assert!(has("r.pipeline"), "{problems:#?}");
    assert!(has("no module declares no.such_key"), "{problems:#?}");
    assert!(has("needs one recommended option"), "{problems:#?}");
    assert!(has("pick 2 templates"), "{problems:#?}");
    assert!(has("{mood} is not filled in"), "{problems:#?}");
    assert!(has("chore is not a task kind"), "{problems:#?}");
    assert!(
        has("engine-mcp is in base_modules and tooling"),
        "{problems:#?}"
    );
}

#[test]
fn the_check_finds_answers_that_break_a_rule() {
    let game = new_game();
    let mut data = game.data.clone();
    let question = data.questions.iter_mut().find(|q| q.id == "world").unwrap();
    let option = question
        .options
        .iter_mut()
        .find(|o| o.id == "levels")
        .unwrap();
    option
        .settings
        .insert("kernel.deterministic".into(), SettingValue::Bool(true));
    option
        .settings
        .insert("math.strict".into(), SettingValue::Bool(false));
    let problems = check_data(&data, &game.catalogue, &game.modules);
    let broken: Vec<String> = problems
        .iter()
        .map(ToString::to_string)
        .filter(|problem| problem.contains("break a rule"))
        .collect();
    assert!(!broken.is_empty(), "{problems:#?}");
    assert!(broken[0].contains("world levels"), "{}", broken[0]);
}

/// A copy of what Create reads: the specs, the questions file and a workspace manifest whose
/// only game is an empty `first-game`, so the tests do not depend on which games the repository
/// holds.
fn temp_project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("euc_new_game_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let real = engine_root();
    copy_dir(
        &real.join("docs/game-engine"),
        &root.join("docs/game-engine"),
    );
    fs::create_dir_all(root.join("engine/games/first-game")).unwrap();
    fs::write(root.join("engine/games/first-game/Cargo.toml"), "").unwrap();
    let manifest = fs::read_to_string(real.join("engine/Cargo.toml")).unwrap();
    let mut in_members = false;
    let mut out = String::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("members = [") {
            in_members = true;
        } else if in_members && trimmed == "]" {
            out.push_str("    \"games/first-game\",\n");
            in_members = false;
        } else if trimmed.starts_with("\"games/") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    fs::write(root.join("engine/Cargo.toml"), out).unwrap();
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
fn create_writes_the_game_and_refuses_it_twice() {
    let root = temp_project("create");
    let game = NewGame::load(&root).unwrap();
    let answers = Answers {
        name: "Sky Pool Drop".into(),
        description: "Drop into the pool from the sky.\nLand clean.".into(),
        ..Answers::default()
    };
    let created = game.create(&answers, "test").unwrap();
    let folder = root.join("engine/games/sky-pool-drop");
    let cargo = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
    assert!(
        cargo.starts_with("[package]\nname = \"sky_pool_drop\"\n"),
        "{cargo}"
    );
    assert!(
        cargo.contains("euc_kernel = { workspace = true }\n"),
        "{cargo}"
    );
    assert!(cargo.contains("unsafe_code = \"forbid\""));
    for line in cargo
        .lines()
        .filter(|line| line.contains("workspace = true }"))
    {
        let name = line.split(' ').next().unwrap();
        assert!(
            game.crates.contains(&name.to_string()),
            "{name} is not an engine crate"
        );
    }
    let lib = fs::read_to_string(folder.join("src/lib.rs")).unwrap();
    assert!(lib.contains("pub struct SkyPoolDropPlugin;"));
    assert!(lib.contains("\"sky-pool-drop\""));
    // A program named after the folder, which Play's Simulate runs through the engine's adapter.
    assert!(
        cargo.contains("\n[[bin]]\nname = \"sky-pool-drop\"\npath = \"src/main.rs\"\n"),
        "{cargo}"
    );
    let program = fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(
        program.contains("use sky_pool_drop::SkyPoolDropPlugin as Plugin;"),
        "{program}"
    );
    assert!(program.contains("const NAME: &str = \"Sky Pool Drop\";"));
    assert!(program.contains("const PROGRAM: &str = \"sky-pool-drop\";"));
    assert!(program.contains("PieGame::new(NAME, desc.tick_rate)"));
    // With no flags it opens the window, and Play's Standalone opens the same one.
    assert!(program.contains("None => window(&args),"), "{program}");
    assert!(program.contains("game.run_with_window(play, || window(&args), |_| app(desc))"));
    assert!(program.contains("EmptyScene::new(client)"));
    assert!(
        cargo.contains("euc_client = { workspace = true }\n"),
        "{cargo}"
    );
    assert!(created
        .files
        .contains(&"engine/games/sky-pool-drop/src/main.rs".to_string()));
    let manifest = load_manifest(&root, "sky-pool-drop").unwrap().unwrap();
    assert_eq!(manifest, created.manifest);
    assert_eq!(manifest.template, "3d_third_person");
    assert_eq!(manifest.preset, "medium");
    assert!(!manifest.waiting.contains(&"settings.preset".to_string()));
    let player = fs::read_to_string(folder.join("config/player-settings.ron")).unwrap();
    assert!(player.contains("medium"), "{player}");
    assert_eq!(manifest.created_by, "test");
    let promise = fs::read_to_string(folder.join("docs/00-promise.md")).unwrap();
    assert!(
        promise.starts_with("# Promise\n\nStatus: Open\n"),
        "{promise}"
    );
    assert!(promise.contains("> Drop into the pool from the sky.\n> Land clean."));
    let open = fs::read_to_string(folder.join("docs/11-open.md")).unwrap();
    assert!(open.contains("- `00-promise.md`") && !open.contains("- `11-open.md`"));
    assert!(folder.join("docs/engine-improvements.md").is_file());
    assert!(folder.join("content/.gitkeep").is_file());
    assert!(
        !folder.join("config/.gitkeep").is_file(),
        "config/ holds the live values"
    );
    assert!(folder.join("README.md").is_file());
    let workspace = fs::read_to_string(root.join("engine/Cargo.toml")).unwrap();
    assert!(workspace.contains("    \"games/first-game\",\n    \"games/sky-pool-drop\",\n]"));
    assert!(created.files.contains(&"engine/Cargo.toml".to_string()));
    assert!(crate::settings::games(&root).contains(&"sky-pool-drop".to_string()));

    // The project's checks still pass with the new game in it.
    let catalogue = crate::settings::load_catalogue(&root).unwrap().catalogue;
    let (values, problems) = crate::settings::load_values(&folder.join("config"), &catalogue);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!values.is_empty(), "the preset is saved");
    assert!(super::check(&root, &catalogue, &game.modules).is_empty());

    let again = game.plan(&answers).unwrap();
    assert!(again.blocked.is_some());
    let err = game.create(&answers, "test").unwrap_err();
    assert!(matches!(err, NewGameError::Exists(_)), "{err}");
    assert_eq!(
        fs::read_to_string(root.join("engine/Cargo.toml")).unwrap(),
        workspace,
        "a refused game changes nothing"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn settling_keeps_answers_that_still_fit() {
    let data = new_game().data;
    let mut given = std::collections::BTreeMap::new();
    given.insert("camera".to_string(), vec!["first_person".to_string()]);
    given.insert("players".to_string(), vec!["online".to_string()]);
    given.insert("platforms".to_string(), vec!["linux".to_string()]);
    let settled = data.settle(&given);
    assert_eq!(settled["dimension"], ["3d"], "recommended");
    assert_eq!(settled["camera"], ["first_person"], "kept");
    assert_eq!(
        settled["players"],
        ["single"],
        "online cannot be picked yet"
    );
    assert_eq!(settled["platforms"], ["linux"]);
    given.insert("dimension".to_string(), vec!["2d".to_string()]);
    let settled = data.settle(&given);
    assert_eq!(
        settled["camera"],
        ["fixed_scene"],
        "a 3D camera does not fit 2D"
    );
    given.insert("platforms".to_string(), Vec::new());
    assert_eq!(
        data.settle(&given)["platforms"],
        ["windows", "linux", "macos"]
    );
}

#[test]
fn the_readme_drops_template_lines_the_game_has_outgrown() {
    let root = temp_project("readme");
    let game = NewGame::load(&root).unwrap();
    game.create(&Answers::new("Lift Shaft"), "test").unwrap();
    let folder = root.join("engine/games/lift-shaft");
    let manifest = load_manifest(&root, "lift-shaft").unwrap().unwrap();
    let catalogue = crate::settings::load_catalogue(&root).unwrap().catalogue;

    // Fresh from the flow: the plugin does nothing and every note is Open, as the README says.
    let progress = game_progress(&root, &manifest);
    assert!(!progress.has_code, "{progress:?}");
    assert!(progress.decided.is_empty());
    assert!(progress.open.contains(&"00-promise.md".to_string()));
    let fresh = fs::read_to_string(folder.join("README.md")).unwrap();
    assert!(fresh.contains("It loads and does nothing else yet."));
    assert!(
        fresh.contains("\n## Play\n\nThe game's program is `src/main.rs`, `lift-shaft`."),
        "{fresh}"
    );
    assert!(fresh.contains("cargo run -p lift_shaft -- --pie --pie-mode simulate"));
    assert!(fresh.contains("\ncargo run -p lift_shaft\n"), "{fresh}");
    assert!(
        fresh.contains("Standalone opens the same window"),
        "{fresh}"
    );
    assert!(fresh.contains("Until then the game has no gameplay code."));
    assert!(fresh.contains("are all Open"));
    assert_eq!(refreshed_readme(&fresh, &progress), None);
    assert!(!refresh_readme(&root, "lift-shaft").unwrap());
    assert!(check(&root, &catalogue, &game.modules).is_empty());

    // The game gets code and a person decides two notes.
    fs::write(folder.join("src/rules.rs"), "pub fn drop() {}\n").unwrap();
    for note in ["00-promise.md", "01-scope.md"] {
        let path = folder.join("docs").join(note);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("Status: Open", "Status: Decided")).unwrap();
    }
    let progress = game_progress(&root, &manifest);
    assert!(progress.has_code);
    assert_eq!(progress.decided, ["00-promise.md", "01-scope.md"]);
    assert_eq!(
        outgrown_readme_lines(&fresh, &progress),
        [
            "that the game has no gameplay code",
            "that the design notes are all Open"
        ]
    );
    let problems: Vec<String> = check(&root, &catalogue, &game.modules)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("README.md still says"),
        "{}",
        problems[0]
    );

    assert!(refresh_readme(&root, "lift-shaft").unwrap());
    let readme = fs::read_to_string(folder.join("README.md")).unwrap();
    assert!(
        readme.contains(
            "`lift_shaft` is a game plugin with a program, `lift-shaft`, that the studio's Play runs.\n"
        ),
        "{readme}"
    );
    assert!(
        readme.contains(
            "\n## Template\n\nThird-person 3D: A third-person pawn and a follow camera.\n"
        ),
        "{readme}"
    );
    assert!(!readme.contains("starter code arrives") && !readme.contains("no gameplay code"));
    assert!(
        readme.contains(
            "Decided in `docs/`: `00-promise.md`, `01-scope.md`. Still Open: `02-pillars.md`"
        ),
        "{readme}"
    );
    assert!(!readme.contains("all Open"));
    // The rest of the README is as the flow wrote it.
    assert!(readme.contains("## Answers\n") && readme.contains("cargo test -p lift_shaft"));
    assert!(
        !refresh_readme(&root, "lift-shaft").unwrap(),
        "a second refresh changes nothing"
    );
    assert!(check(&root, &catalogue, &game.modules).is_empty());

    // A hand-edited plugin counts as code too, and a game the flow did not make is left alone.
    let mut alone = progress.clone();
    alone.decided.clear();
    fs::remove_file(folder.join("src/rules.rs")).unwrap();
    assert!(!game_progress(&root, &manifest).has_code);
    let lib = folder.join("src/lib.rs");
    let text = fs::read_to_string(&lib).unwrap();
    fs::write(&lib, text.replace("adds no game state", "adds the rules")).unwrap();
    assert!(game_progress(&root, &manifest).has_code);
    fs::write(&lib, text).unwrap();
    // So does a program that does more than the flow's.
    let main = folder.join("src/main.rs");
    let program = fs::read_to_string(&main).unwrap();
    fs::write(
        &main,
        program.replace("EmptyScene::new(client)", "Level::new(client)"),
    )
    .unwrap();
    assert!(game_progress(&root, &manifest).has_code);
    assert!(!refresh_readme(&root, "two-up").unwrap());
    // With every note Decided the line says so.
    alone.decided = vec!["00-promise.md".into()];
    alone.open.clear();
    let all = refreshed_readme(&fresh, &alone).unwrap();
    assert!(
        all.contains("\n## Design\n\nEvery design note in `docs/` is Decided.\n"),
        "{all}"
    );
    let _ = fs::remove_dir_all(&root);
}
