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
        .plan(&Answers::new("Rooftop Run").choose("systems", &["wind", "crowds", "cutscenes"]))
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
    let plan = game.plan(&Answers::new("  Rooftop Run ")).unwrap();
    assert_eq!(plan.name, "Rooftop Run");
    assert_eq!(plan.slug, "rooftop-run");
    assert_eq!(plan.crate_name, "rooftop_run");
    assert_eq!(plan.plugin, "RooftopRunPlugin");
    assert_eq!(plan.folder, "engine/games/rooftop-run");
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
        "engine/games/rooftop-run/config/player-settings.ron"
    );
    // Create is blocked exactly when the game's folder already exists, as Rooftop Run's
    // does while it is in this repository.
    if engine_root().join(&plan.folder).exists() {
        assert!(plan
            .blocked
            .as_deref()
            .is_some_and(|why| why.contains("rooftop-run")));
    } else {
        assert_eq!(plan.blocked, None);
    }
    let titles: Vec<&str> = plan.tasks.iter().map(|task| task.title.as_str()).collect();
    assert!(titles.contains(&"Write the promise for Rooftop Run"));
    assert!(titles.contains(&"Greybox the first scene of Rooftop Run"));
    let promise = &plan.tasks[0];
    assert!(promise
        .intent
        .contains("engine/games/rooftop-run/docs/00-promise.md"));
    assert!(promise.intent.contains("nothing yet"));
    assert!(plan.tasks.iter().all(|task| !task.intent.contains('{')));
    let paths: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
    assert!(paths.contains(&"engine/games/rooftop-run/Cargo.toml"));
    assert!(paths.contains(&"engine/games/rooftop-run/src/main.rs"));
    assert!(paths.contains(&"engine/games/rooftop-run/docs/11-open.md"));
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
    assert_eq!(slug("Rooftop Run").unwrap(), "rooftop-run");
    assert_eq!(slug("Café Ölé!").unwrap(), "cafe-ole");
    assert_eq!(slug("1942: Again").unwrap(), "game-1942-again");
    assert_eq!(slug("  --First  Game--  ").unwrap(), "first-game");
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
    for file in [
        "Cargo.lock",
        "rust-toolchain.toml",
        ".gitignore",
        "clippy.toml",
        "rustfmt.toml",
    ] {
        fs::copy(
            real.join("engine").join(file),
            root.join("engine").join(file),
        )
        .unwrap();
    }
    for (from, _) in super::scaffold::AGENT_FILES {
        let to = root.join(from);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(real.join(from), to).unwrap();
    }
    // The engine commits its lock (BUILD-17), but the fixture's own `.gitignore` leaves it out,
    // as an engine commit from before that did: the no-lock case. The lock case adds it with -f.
    let mut ignore = fs::read_to_string(root.join("engine/.gitignore")).unwrap();
    ignore.push_str("Cargo.lock\n");
    fs::write(root.join("engine/.gitignore"), ignore).unwrap();
    root
}

/// Copies `from` into `to`, leaving out build output (`target/`).
fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() && path.file_name().unwrap() == "target" {
            continue;
        }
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
        name: "Rooftop Run".into(),
        description: "Drop into the pool from the sky.\nLand clean.".into(),
        ..Answers::default()
    };
    let created = game.create(&answers, "test").unwrap();
    let folder = root.join("engine/games/rooftop-run");
    let cargo = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
    assert!(
        cargo.starts_with("[package]\nname = \"rooftop_run\"\n"),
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
    assert!(lib.contains("pub struct RooftopRunPlugin;"));
    assert!(lib.contains("\"rooftop-run\""));
    // A program named after the folder, which Play's Simulate runs through the engine's adapter.
    assert!(
        cargo.contains("\n[[bin]]\nname = \"rooftop-run\"\npath = \"src/main.rs\"\n"),
        "{cargo}"
    );
    let program = fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(
        program.contains("use rooftop_run::RooftopRunPlugin as Plugin;"),
        "{program}"
    );
    assert!(program.contains("const NAME: &str = \"Rooftop Run\";"));
    assert!(program.contains("const PROGRAM: &str = \"rooftop-run\";"));
    assert!(program.contains("PieGame::new(NAME, kernel.tick_rate)"));
    // With no flags it opens the window, and Play's Standalone opens the same one.
    assert!(
        program.contains("None => window(&args, kernel),"),
        "{program}"
    );
    assert!(
        program.contains("game.run_with_window(play, || window(&args, kernel), |_| app(kernel))")
    );
    // The kernel boots from the game's config folder with Play's session values (KERN-23).
    assert!(program.contains("concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/config\")"));
    assert!(program.contains("AppDesc::from_game_config(Path::new(DEV_CONFIG), &session)"));
    assert!(program.contains("desc.kernel = kernel;"));
    assert!(program.contains("EmptyScene::new(client)"));
    // The engine's workspace line for the client is lean (MCP-18), so a game without a
    // template crate turns its defaults back on.
    assert!(
        cargo.contains("euc_client = { workspace = true, features = [\"default\"] }\n"),
        "{cargo}"
    );
    assert!(created
        .files
        .contains(&"engine/games/rooftop-run/src/main.rs".to_string()));
    let manifest = load_manifest(&root, "rooftop-run").unwrap().unwrap();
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
    assert!(workspace.contains("    \"games/first-game\",\n    \"games/rooftop-run\",\n]"));
    assert!(created.files.contains(&"engine/Cargo.toml".to_string()));
    assert!(crate::settings::games(&root).contains(&"rooftop-run".to_string()));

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

/// Runs git in `dir` with a fixed identity; panics when it fails.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Makes `root` a git repository with everything in it committed, and returns the commit.
fn commit_all(root: &Path) -> String {
    git(root, &["init", "-q"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "engine"]);
    git(root, &["rev-parse", "HEAD"])
}

/// A folder beside the temporary project, outside its checkout.
fn outside(root: &Path, name: &str) -> PathBuf {
    let dir = root.with_file_name(format!(
        "{}_{name}",
        root.file_name().unwrap().to_string_lossy()
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn claude_md_names_only_what_the_pinned_commit_has() {
    // A commit with the guide but without the skill: CLAUDE.md names the guide at that commit
    // and no skill, and no skill file is written.
    let root = temp_project("repository_no_skill");
    for (from, _) in super::scaffold::AGENT_FILES {
        fs::remove_file(root.join(from)).unwrap();
    }
    let guide = root.join(super::scaffold::GUIDE_FILE);
    fs::create_dir_all(guide.parent().unwrap()).unwrap();
    fs::write(&guide, "# Making a game\n").unwrap();
    let rev = commit_all(&root);
    let game = NewGame::load(&root).unwrap();
    let engine = EngineRef::new(ENGINE_GIT, &rev).unwrap();
    let repository = outside(&root, "out").join("kite-field");
    game.create_repository(&Answers::new("Kite Field"), "test", &repository, &engine)
        .unwrap();
    let claude = fs::read_to_string(repository.join("CLAUDE.md")).unwrap();
    assert!(
        claude.contains("read the engine's game guide at that commit, `docs/guide/README.md`"),
        "{claude}"
    );
    assert!(!claude.contains("main"), "{claude}");
    assert!(!claude.contains("skill"), "{claude}");
    for (_, to) in super::scaffold::AGENT_FILES {
        assert!(!repository.join(to).exists(), "{to}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_game_in_its_own_repository_pins_the_engine_by_git() {
    let root = temp_project("repository");
    let rev = commit_all(&root);
    let game = NewGame::load(&root).unwrap();
    let answers = Answers::new("Rooftop Run");
    let engine = EngineRef::new(ENGINE_GIT, &rev).unwrap();
    let out = outside(&root, "out");
    let repository = out.join("rooftop-run");
    let workspace = fs::read_to_string(root.join("engine/Cargo.toml")).unwrap();
    let created = game
        .create_repository(&answers, "test", &repository, &engine)
        .unwrap();

    // The game crate as in the workspace, at the repository's root, which is its workspace.
    let cargo = fs::read_to_string(repository.join("Cargo.toml")).unwrap();
    assert!(
        cargo.starts_with("[package]\nname = \"rooftop_run\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.99\"\npublish = false\n"),
        "{cargo}"
    );
    assert!(!cargo.contains(".workspace = true"), "{cargo}");
    assert!(
        cargo.contains("\n[workspace]\nresolver = \"3\"\n"),
        "{cargo}"
    );
    let plan = game.plan(&answers).unwrap();
    for name in &plan.crates {
        let member = if name == "euc_client" {
            format!("{name} = {{ workspace = true, features = [\"default\"] }}\n")
        } else {
            format!("{name} = {{ workspace = true }}\n")
        };
        assert!(cargo.contains(&member), "{name}: {cargo}");
        // The engine's own `default-features = false` lines keep it, as KERN-16 and AUD-12 need.
        let lean = workspace.lines().any(|line| {
            line.starts_with(&format!("{name} = ")) && line.contains("default-features = false")
        });
        let features = if lean {
            ", default-features = false"
        } else {
            ""
        };
        assert!(
            cargo.contains(&format!(
                "{name} = {{ git = \"{ENGINE_GIT}\", rev = \"{rev}\"{features} }}\n"
            )),
            "{name}: {cargo}"
        );
    }
    assert!(plan.crates.contains(&"euc_audio".to_string()));
    assert!(cargo.contains("euc_audio = { git"), "{cargo}");
    for file in REPOSITORY_FILES {
        assert!(repository.join(file).is_file(), "{file}");
    }
    // A commit with no lockfile (from before BUILD-17) hands none on, and the working tree's is
    // never used.
    assert!(root.join("engine/Cargo.lock").is_file());
    assert!(!repository.join("Cargo.lock").exists());
    assert_eq!(
        fs::read_to_string(repository.join("rust-toolchain.toml")).unwrap(),
        fs::read_to_string(root.join("engine/rust-toolchain.toml")).unwrap()
    );
    // MCP-20: the engine's server from the same commit Cargo.toml pins, serving the repository,
    // with no credential; the engine's lint and format settings from that commit; and the
    // README says how to install the server.
    let mcp = fs::read_to_string(repository.join(".mcp.json")).unwrap();
    assert!(
        mcp.contains(&format!(
            "\"command\": \".eucalyptus/mcp/{rev}/bin/eucalyptus-mcp\""
        )),
        "{mcp}"
    );
    assert!(
        mcp.contains("\"args\": [\"serve\", \"--root\", \".\"]"),
        "{mcp}"
    );
    assert!(!mcp.contains('@'), "{mcp}");
    assert!(cargo.contains(&format!("rev = \"{rev}\"")), "{cargo}");
    for (from, to) in euc_knowledge_lint_files() {
        assert_eq!(
            fs::read_to_string(repository.join(to)).unwrap(),
            fs::read_to_string(root.join(from)).unwrap(),
            "{to}"
        );
    }
    // The engine's game guide at the pinned commit, and its skill from that commit.
    let claude = fs::read_to_string(repository.join("CLAUDE.md")).unwrap();
    assert!(claude.contains(&format!("pinned at `{rev}`")), "{claude}");
    assert!(
        claude.contains("`docs/guide/README.md` on the engine's `main`"),
        "{claude}"
    );
    assert!(claude.contains("`make-a-game` skill"), "{claude}");
    for (from, to) in super::scaffold::AGENT_FILES {
        assert_eq!(
            fs::read_to_string(repository.join(to)).unwrap(),
            fs::read_to_string(root.join(from)).unwrap(),
            "{to}"
        );
    }
    let readme = fs::read_to_string(repository.join("README.md")).unwrap();
    assert!(
        readme.contains(&format!(
            "cargo install --locked --git {ENGINE_GIT} --rev {rev} euc_engine_mcp --bin eucalyptus-mcp --root .eucalyptus/mcp/{rev}"
        )),
        "{readme}"
    );
    let config = fs::read_to_string(repository.join(".cargo/config.toml")).unwrap();
    assert!(
        config.contains("[net]\ngit-fetch-with-cli = true\n"),
        "{config}"
    );
    let ignore = fs::read_to_string(repository.join(".gitignore")).unwrap();
    assert!(ignore.contains("/.eucalyptus/"), "{ignore}");
    assert!(repository.join("src/main.rs").is_file());
    assert!(repository.join("docs/engine-improvements.md").is_file());
    assert!(repository.join("content/.gitkeep").is_file());

    // game.ron records the engine, and the README how to build.
    let manifest_text = fs::read_to_string(repository.join("game.ron")).unwrap();
    assert!(
        manifest_text.contains("in the engine repository"),
        "{manifest_text}"
    );
    let manifest: GameManifest = euc_reflect::from_ron(&manifest_text).unwrap();
    assert_eq!(manifest.engine.as_ref(), Some(&engine));
    assert_eq!(manifest, created.manifest);
    let readme = fs::read_to_string(repository.join("README.md")).unwrap();
    assert!(readme.contains("From the repository root:"), "{readme}");
    assert!(
        readme.contains("## Building") && readme.contains(&rev),
        "{readme}"
    );
    assert!(readme.contains("Commit the `Cargo.lock` the first build writes"));

    // The plan names the same files, its tasks name nothing in the engine, and the engine's
    // workspace is untouched.
    let mut planned = plan.clone();
    planned.in_repository();
    for task in &planned.tasks {
        assert!(!task.intent.contains("engine/"), "{}", task.intent);
        assert!(
            task.write_set
                .iter()
                .all(|path| !path.starts_with("engine/")),
            "{task:?}"
        );
    }
    assert!(planned
        .tasks
        .iter()
        .any(|task| task.write_set.contains(&"docs/00-promise.md".to_string())));
    assert_eq!(created.plan.tasks, planned.tasks);
    let mut planned: Vec<&str> = planned
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    let mut written: Vec<&str> = created.files.iter().map(String::as_str).collect();
    planned.sort();
    written.sort();
    assert_eq!(planned, written);
    assert_eq!(
        fs::read_to_string(root.join("engine/Cargo.toml")).unwrap(),
        workspace
    );
    assert!(!root.join("engine/games/rooftop-run").exists());

    // A folder with files in it is refused and left as it was.
    let err = game
        .create_repository(&answers, "test", &repository, &engine)
        .unwrap_err();
    assert!(matches!(err, NewGameError::Exists(_)), "{err}");
    // An empty folder is used, and a name with spaces and accents is fine.
    let empty = out.join("dossier vidé");
    fs::create_dir_all(&empty).unwrap();
    game.create_repository(&answers, "test", &empty, &engine)
        .unwrap();
    assert!(empty.join("game.ron").is_file());

    // A folder inside the engine checkout is refused, and so is a commit the checkout lacks.
    let inside = game
        .create_repository(&answers, "test", &root.join("games/inside"), &engine)
        .unwrap_err();
    assert!(
        inside.to_string().contains("inside the engine checkout"),
        "{inside}"
    );
    assert!(!root.join("games/inside").exists());
    let missing = EngineRef::new(ENGINE_GIT, "0123456789abcdef0123456789abcdef01234567").unwrap();
    let err = game
        .create_repository(&answers, "test", &out.join("missing"), &missing)
        .unwrap_err();
    assert!(err.to_string().contains("fetch it first"), "{err}");
    assert!(!out.join("missing").exists());

    // A commit that has a lockfile hands it on, not the working tree's.
    git(&root, &["add", "-f", "engine/Cargo.lock"]);
    git(&root, &["commit", "-q", "-m", "lock"]);
    let locked = EngineRef::new(ENGINE_GIT, &git(&root, &["rev-parse", "HEAD"])).unwrap();
    let committed_lock = fs::read_to_string(root.join("engine/Cargo.lock")).unwrap();
    fs::write(
        root.join("engine/Cargo.lock"),
        "# changed after the commit\n",
    )
    .unwrap();
    let made = game
        .create_repository(&answers, "test", &out.join("locked"), &locked)
        .unwrap();
    assert!(made.files.contains(&"Cargo.lock".to_string()));
    assert_eq!(
        fs::read_to_string(out.join("locked/Cargo.lock")).unwrap(),
        committed_lock
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&out);
}

#[test]
fn the_default_engine_commit_must_be_on_a_remote_branch() {
    let root = temp_project("current");
    let not_git = EngineRef::current(&root, ENGINE_GIT).unwrap_err();
    assert!(
        not_git.to_string().contains("not a git checkout"),
        "{not_git}"
    );
    let rev = commit_all(&root);
    let unpushed = EngineRef::current(&root, ENGINE_GIT).unwrap_err();
    assert!(
        unpushed.to_string().contains("no remote branch"),
        "{unpushed}"
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let pushed = EngineRef::current(&root, ENGINE_GIT).unwrap();
    assert_eq!(pushed.rev, rev);
    assert_eq!(pushed.git, ENGINE_GIT);

    // From a worktree, the default folder is beside the main checkout, and folders inside the
    // checkout or any worktree are refused.
    let tree = outside(&root, "tree");
    git(
        &root,
        &["worktree", "add", "-q", &tree.display().to_string()],
    );
    let main = root.canonicalize().unwrap();
    assert_eq!(
        default_repository(&tree, "lift-shaft"),
        main.parent().unwrap().join("lift-shaft")
    );
    for inside in [tree.join("x"), root.join("y/z"), tree.join("a/../b")] {
        assert!(
            check_outside_engine(&tree, &inside).is_err(),
            "{}",
            inside.display()
        );
    }
    assert!(check_outside_engine(&tree, &main.parent().unwrap().join("lift-shaft")).is_ok());
    let _ = fs::remove_dir_all(&tree);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn engine_refs_are_full_commits_at_urls_without_credentials() {
    let rev = "0123456789abcdef0123456789abcdef01234567";
    assert!(EngineRef::new(ENGINE_GIT, rev).is_ok());
    for good in [
        "ssh://git@example.com/engine.git",
        "file:///C:/src/eucalyptus",
        "HTTPS://example.com/engine",
    ] {
        assert!(EngineRef::new(good, rev).is_ok(), "{good}");
    }
    for bad in ["abc123", "main", &rev.to_uppercase(), &format!("{rev}0")] {
        assert!(EngineRef::new(ENGINE_GIT, bad).is_err(), "{bad}");
    }
    for (url, why) in [
        ("https://user:token@example.com/engine", "credential"),
        ("HTTPS://user:tok@example.com/e", "credential"),
        ("http://token@example.com/e", "credential"),
        ("ssh://git:password@example.com/e", "credential"),
        ("https://example.com/e\"x", "quotes"),
        ("file:///C:\\src\\eucalyptus", "backslashes"),
        ("https://example.com/e?token=1", "query"),
        ("https://example.com/e#frag", "query"),
        ("git@example.com:engine.git", "not a URL"),
        ("../eucalyptus", "not a URL"),
        ("ftp://example.com/e", "scheme"),
    ] {
        let err = EngineRef::new(url, rev).unwrap_err().to_string();
        assert!(err.contains(why), "{url}: {err}");
        assert!(err.starts_with("engine: engine_git"), "{err}");
    }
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
    assert!(!refresh_readme(&root, "no-such-game").unwrap());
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

/// Answers that pick template `id`, named `name`.
fn answers_for_template(data: &NewGameData, id: &str, name: &str) -> Answers {
    let (question, option) = data
        .questions
        .iter()
        .flat_map(|question| {
            question
                .options
                .iter()
                .map(move |option| (question, option))
        })
        .find(|(_, option)| option.template.as_deref() == Some(id))
        .unwrap();
    let mut answers = Answers::new(name);
    if let Some((earlier, answer)) = &option.when {
        answers = answers.choose(earlier, &[answer]);
    }
    answers.choose(&question.id, &[&option.id])
}

/// The template the starter fixture stands in for: the real one's id, so its placeholders are
/// the real ones.
const STARTER: &str = "2d_top_down";

/// The starter fixture's manifest: a game-shaped crate with its own workspace, pinning the engine
/// at `engine` as a real starter does.
fn starter_manifest_at(engine: &str) -> String {
    format!(
        r#"[package]
name = "template_2d_top_down"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish.workspace = true

[dependencies]
euc_client = {{ workspace = true }}
euc_input = {{ workspace = true }}
euc_kernel = {{ workspace = true }}

[[bin]]
name = "template-2d-top-down"
path = "src/main.rs"

[workspace]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.99"
publish = false

# Every engine crate at the same commit.
[workspace.dependencies]
euc_client = {{ git = "{ENGINE_GIT}", rev = "{engine}", default-features = false }}
euc_input = {{ git = "{ENGINE_GIT}", rev = "{engine}", default-features = false, features = ["devices"] }}
euc_kernel = {{ git = "{ENGINE_GIT}", rev = "{engine}" }}

[profile.dev]
debug = 0
"#
    )
}

const STARTER_LIB: &str = "//! The starter's plugin.\n\npub struct Template2dTopDownPlugin;\n\npub const NAME: &str = \"template-2d-top-down\";\n";
const STARTER_MAIN: &str = "use template_2d_top_down::Template2dTopDownPlugin as Plugin;\n\nconst NAME: &str = \"Template Game Name\";\nconst PROGRAM: &str = \"template-2d-top-down\";\nconst CONTENT_VAR: &str = \"TEMPLATE_2D_TOP_DOWN_CONTENT\";\n";
const STARTER_LOCK: &str = "version = 4\n\n[[package]]\nname = \"template_2d_top_down\"\nversion = \"0.1.0\"\ndependencies = [\n \"euc_client\",\n]\n";

/// A starter repository beside `root`, with one commit pinning engine commit `engine`, served by
/// commit id as a hosted one is. Returns its `file://` URL and the commit.
fn starter_fixture(root: &Path, engine: &str) -> (PathBuf, String) {
    let dir = outside(root, "starter");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("content")).unwrap();
    fs::create_dir_all(dir.join("scripts")).unwrap();
    fs::write(dir.join("Cargo.toml"), starter_manifest_at(engine)).unwrap();
    fs::write(dir.join("Cargo.lock"), STARTER_LOCK).unwrap();
    fs::write(dir.join("src/lib.rs"), STARTER_LIB).unwrap();
    fs::write(dir.join("src/main.rs"), STARTER_MAIN).unwrap();
    fs::write(dir.join("content/.gitkeep"), "").unwrap();
    // The starter's own files, which a game does not get.
    fs::write(dir.join("README.md"), "# The starter\n").unwrap();
    fs::write(dir.join("LICENSE"), "MIT No Attribution\n").unwrap();
    fs::write(dir.join("scripts/check.sh"), "cargo test\n").unwrap();
    fs::write(dir.join("rust-toolchain.toml"), "[toolchain]\n").unwrap();
    let rev = commit_all(&dir);
    git(&dir, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    (dir, rev)
}

/// Points the temporary project's 2D top-down template at starter commit `rev`, recorded as
/// pinning engine commit `engine`, and returns the flow reading it from `starter` by `file://`.
fn with_starter(root: &Path, starter: &Path, rev: &str, engine: &str) -> NewGame {
    let path = root.join(DATA_FILE);
    let text = fs::read_to_string(&path).unwrap();
    let data = NewGameData::from_ron(&text).unwrap();
    let source = data.template(STARTER).unwrap().source.clone().unwrap();
    let text = text
        .replace(&source.rev, rev)
        .replace(&source.engine, engine);
    fs::write(&path, text).unwrap();
    let mut game = NewGame::load(root).unwrap();
    game.template_git = Some(file_url(starter));
    game
}

/// The `file://` URL of the absolute folder `dir`, as `template_git` takes it: forward slashes,
/// `file:///C:/...` on Windows, and other bytes than a URL's plain ones percent-encoded.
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
    assert!(super::templates::check_starter_url(&file_url(Path::new("/tmp/a b")), true).is_ok());
    if cfg!(windows) {
        let url = file_url(Path::new(r"C:\Users\x\starter"));
        assert_eq!(url, "file:///C:/Users/x/starter");
        assert!(super::templates::check_starter_url(&url, true).is_ok());
    }
}

/// A name with a quote and a backslash, which the program's string literal must keep.
const TRICKY_NAME: &str = "Quote \"Run\" \\ Back";

/// Every file under `dir`, relative to it, but `target/`.
fn files_under(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "target" {
                    walk(&path, &format!("{prefix}{name}/"), out);
                }
            } else {
                out.push((
                    format!("{prefix}{name}"),
                    fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    walk(dir, "", &mut out);
    out.sort();
    out
}

#[test]
fn a_game_from_a_template_has_no_placeholders_left() {
    let root = temp_project("placeholders");
    let engine_rev = commit_all(&root);
    let (starter, starter_rev) = starter_fixture(&root, &engine_rev);
    let game = with_starter(&root, &starter, &starter_rev, &engine_rev);
    let answers = answers_for_template(&game.data, STARTER, TRICKY_NAME);
    let plan = game.plan(&answers).unwrap();
    let source = plan.template.source.clone().unwrap();
    assert_eq!(
        (source.git.as_str(), source.rev.as_str()),
        (file_url(&starter).as_str(), starter_rev.as_str())
    );
    assert_eq!(plan.template.engine.as_deref(), Some(engine_rev.as_str()));
    let placeholders = template_placeholders(STARTER, &plan);
    let in_workspace = game.create(&answers, "test").unwrap();
    assert!(
        in_workspace.warnings[0].contains("working tree"),
        "{:?}",
        in_workspace.warnings
    );
    let folder = root.join(&in_workspace.plan.folder);
    let out = outside(&root, "out");
    let repository = out.join("game");
    let engine = EngineRef::new(ENGINE_GIT, &engine_rev).unwrap();
    let made = game
        .create_repository(&answers, "test", &repository, &engine)
        .unwrap();
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    for dir in [&folder, &repository] {
        let files = files_under(dir);
        for (path, text) in &files {
            for (placeholder, _) in &placeholders {
                assert!(
                    !text.contains(placeholder.as_str()),
                    "{path}: {placeholder}"
                );
            }
            assert!(!text.contains("Template Game Name"), "{path}");
        }
        // The starter's manifest and code, and none of its own files.
        for path in [
            "Cargo.toml",
            "src/lib.rs",
            "src/main.rs",
            "content/.gitkeep",
        ] {
            assert!(files.iter().any(|(written, _)| written == path), "{path}");
        }
        for path in ["LICENSE", "scripts/check.sh"] {
            assert!(!dir.join(path).exists(), "{path}");
        }
        let readme = fs::read_to_string(dir.join("README.md")).unwrap();
        assert!(
            readme.starts_with(&format!("# {TRICKY_NAME}\n")),
            "{readme}"
        );
        assert!(
            readme.contains(&format!("at commit `{starter_rev}`")),
            "{readme}"
        );
        assert!(!readme.contains("does nothing else yet"), "{readme}");
        let program = fs::read_to_string(dir.join("src/main.rs")).unwrap();
        assert!(
            program.contains("const NAME: &str = \"Quote \\\"Run\\\" \\\\ Back\";"),
            "{program}"
        );
        assert!(program.contains("const PROGRAM: &str = \"quote-run-back\";"));
        assert!(program.contains("use quote_run_back::QuoteRunBackPlugin as Plugin;"));
        assert!(program.contains("QUOTE_RUN_BACK_CONTENT"));
        let lib = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(lib.contains("pub struct QuoteRunBackPlugin;"), "{lib}");
        assert!(lib.contains("\"quote-run-back\""), "{lib}");
        let manifest = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        assert!(manifest.contains(&starter_rev), "{manifest}");
    }
    // In the workspace, the starter's workspace tables are gone and its lines are the members'.
    let member = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
    assert_eq!(
        member,
        "[package]\nname = \"quote_run_back\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\npublish.workspace = true\n\n[dependencies]\neuc_client = { workspace = true }\neuc_input = { workspace = true }\neuc_kernel = { workspace = true }\n\n[[bin]]\nname = \"quote-run-back\"\npath = \"src/main.rs\"\n"
    );
    // In its own repository, every engine line is at the engine commit, leaving defaults out
    // where the engine's or the starter's line did and keeping the starter's features.
    let cargo = fs::read_to_string(repository.join("Cargo.toml")).unwrap();
    let pin = |name: &str, extra: &str| {
        format!("{name} = {{ git = \"{ENGINE_GIT}\", rev = \"{engine_rev}\"{extra} }}\n")
    };
    for line in [
        pin("euc_client", ", default-features = false"),
        pin(
            "euc_input",
            ", default-features = false, features = [\"devices\"]",
        ),
        pin("euc_kernel", ""),
    ] {
        assert!(cargo.contains(&line), "{line}: {cargo}");
    }
    assert!(
        cargo.starts_with("[package]\nname = \"quote_run_back\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.99\"\npublish = false\n"),
        "{cargo}"
    );
    assert!(!cargo.contains("[profile"), "{cargo}");
    assert_eq!(cargo.matches("[workspace]").count(), 1, "{cargo}");
    // At the starter's engine commit the game gets the starter's lock, naming the game's crate,
    // so a `--locked` build does not rewrite it.
    let lock = fs::read_to_string(repository.join("Cargo.lock")).unwrap();
    assert_eq!(
        lock,
        STARTER_LOCK.replace("template_2d_top_down", "quote_run_back")
    );
    let saved = load_manifest(&root, &plan.slug).unwrap().unwrap();
    assert_eq!(
        saved.template_source,
        Some(StarterRef {
            git: file_url(&starter),
            rev: starter_rev.clone()
        })
    );
    // A game fresh from the starter has no code of its own yet; a new file is its own.
    assert!(!game_progress(&root, &saved).has_code);
    fs::write(folder.join("src/rules.rs"), "pub fn drop() {}\n").unwrap();
    assert!(game_progress(&root, &saved).has_code);
    // `template_` names are the templates'.
    let err = game
        .plan(&Answers::new("Template 2D Top Down"))
        .unwrap_err();
    assert!(err.to_string().contains("kept for the engine"), "{err}");
    for dir in [&root, &out, &starter] {
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn a_starter_is_fetched_once_and_then_read_from_the_cache() {
    let root = temp_project("starter_cache");
    let engine_rev = commit_all(&root);
    let (starter, first) = starter_fixture(&root, &engine_rev);
    fs::write(starter.join("src/lib.rs"), "// second\n").unwrap();
    git(&starter, &["add", "-A"]);
    git(&starter, &["commit", "-q", "-m", "second"]);
    let game = with_starter(&root, &starter, &first, &engine_rev);
    let answers = answers_for_template(&game.data, STARTER, "Kite Field");
    // Planning never fetches: it lists the manifest and src/.
    let plan = game.plan(&answers).unwrap();
    assert!(!plan.template.cached);
    let listed: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
    assert!(
        listed.contains(&"engine/games/kite-field/src/"),
        "{listed:?}"
    );
    let cache = root.join(TEMPLATE_CACHE).join(format!("{STARTER}.git"));
    assert!(!cache.exists());
    // Making the game fetches the recorded commit, not the repository's newest.
    let made = game.create(&answers, "test").unwrap();
    assert!(cache.join("HEAD").is_file());
    let lib = fs::read_to_string(root.join(&made.plan.folder).join("src/lib.rs")).unwrap();
    assert!(
        lib.contains("KiteFieldPlugin") && !lib.contains("second"),
        "{lib}"
    );
    fs::remove_dir_all(root.join(&made.plan.folder)).unwrap();
    // Once cached, the starter needs no network, and the plan lists its files.
    fs::remove_dir_all(&starter).unwrap();
    let plan = game.plan(&answers).unwrap();
    assert!(plan.template.cached);
    let listed: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
    assert!(
        listed.contains(&"engine/games/kite-field/src/lib.rs"),
        "{listed:?}"
    );
    game.create(&answers, "test").unwrap();
    // A commit that is not cached and cannot be fetched says where from and how to get it.
    let mut other = game.clone();
    other.template_rev = Some("0123456789abcdef0123456789abcdef01234567".into());
    fs::remove_dir_all(root.join(&made.plan.folder)).unwrap();
    let err = other.create(&answers, "test").unwrap_err().to_string();
    assert!(
        err.contains("could not be fetched") && err.contains(&file_url(&starter)),
        "{err}"
    );
    assert!(err.contains("gh auth setup-git"), "{err}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_engine_commit_must_descend_from_the_starters() {
    let root = temp_project("starter_engine");
    let older = commit_all(&root);
    fs::write(root.join("engine/README-x.md"), "x\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "pinned"]);
    let pinned = git(&root, &["rev-parse", "HEAD"]);
    fs::write(root.join("engine/README-y.md"), "y\n").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "newer"]);
    let newer = git(&root, &["rev-parse", "HEAD"]);
    let (starter, starter_rev) = starter_fixture(&root, &pinned);
    let game = with_starter(&root, &starter, &starter_rev, &pinned);
    let answers = answers_for_template(&game.data, STARTER, "Kite Field");
    let out = outside(&root, "out");
    // A newer engine commit is allowed with a warning, and gets the engine's lock, not the
    // starter's (this engine commits none).
    let made = game
        .create_repository(
            &answers,
            "test",
            &out.join("newer"),
            &EngineRef::new(ENGINE_GIT, &newer).unwrap(),
        )
        .unwrap();
    assert!(
        made.warnings.len() == 1 && made.warnings[0].contains(&pinned),
        "{:?}",
        made.warnings
    );
    assert!(!out.join("newer/Cargo.lock").exists());
    // An older one is refused, and writes nothing.
    let err = game
        .create_repository(
            &answers,
            "test",
            &out.join("older"),
            &EngineRef::new(ENGINE_GIT, &older).unwrap(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("does not descend from") && err.contains(&pinned),
        "{err}"
    );
    assert!(!out.join("older").exists());
    // From another engine URL the starter's lock is not handed on either.
    let fork = EngineRef::new("https://example.com/fork/eucalyptus", &pinned).unwrap();
    game.create_repository(&answers, "test", &out.join("fork"), &fork)
        .unwrap();
    assert!(!out.join("fork/Cargo.lock").exists());
    // new-game.ron recording another engine commit than the starter pins is refused.
    let wrong = with_starter(&root, &starter, &starter_rev, &newer);
    let err = wrong
        .create_repository(
            &answers,
            "test",
            &out.join("wrong"),
            &EngineRef::new(ENGINE_GIT, &pinned).unwrap(),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("records engine commit"), "{err}");
    for dir in [&root, &out, &starter] {
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn starter_sources_are_checked_without_the_network() {
    // Overrides: https, or file:// for a local clone; no user, port or short commit.
    let rev = "0123456789abcdef0123456789abcdef01234567";
    assert!(StarterRef::new("https://example.com/starter", rev, false).is_ok());
    assert!(StarterRef::new("file:///tmp/starter", rev, true).is_ok());
    for (git, rev, allow_file) in [
        ("file:///tmp/starter", rev, false),
        ("http://example.com/starter", rev, true),
        ("https://user@example.com/starter", rev, true),
        ("https://example.com:8443/starter", rev, true),
        ("https://example.com/starter", "0123456", true),
    ] {
        assert!(
            StarterRef::new(git, rev, allow_file).is_err(),
            "{git} {rev}"
        );
    }
    // new-game.ron: formats only, and never file://.
    let game = new_game();
    let mut data = game.data.clone();
    let template = data
        .templates
        .iter_mut()
        .find(|template| template.source.is_some())
        .unwrap();
    let source = template.source.as_mut().unwrap();
    source.git = "file:///tmp/starter".into();
    source.engine = "main".into();
    let problems: Vec<String> = check_data(&data, &game.catalogue, &game.modules)
        .iter()
        .map(ToString::to_string)
        .collect();
    let has = |text: &str| problems.iter().any(|problem| problem.contains(text));
    assert!(has("read over https"), "{problems:#?}");
    assert!(has("source engine `main`"), "{problems:#?}");
    // Overrides on a template with no repository are refused.
    let mut game = new_game();
    game.template_rev = Some(rev.into());
    let err = game.plan(&Answers::new("Night Kerb")).unwrap_err();
    assert!(err.to_string().contains("has none"), "{err}");
}

#[test]
fn template_settings_are_saved() {
    let root = temp_project("template_settings");
    let engine_rev = commit_all(&root);
    let (starter, starter_rev) = starter_fixture(&root, &engine_rev);
    let game = with_starter(&root, &starter, &starter_rev, &engine_rev);
    for template in game
        .data
        .templates
        .iter()
        .filter(|t| !t.settings.is_empty())
    {
        let answers = answers_for_template(&game.data, &template.id, "Kite Field");
        let plan = game.plan(&answers).unwrap();
        for (key, value) in &template.settings {
            let planned = setting(&plan, key).unwrap();
            assert_eq!(&planned.value, value, "{key}");
            assert!(
                planned.because.contains(&template.name),
                "{}",
                planned.because
            );
        }
        game.create(&answers, "test").unwrap();
        let catalogue = crate::settings::load_catalogue(&root).unwrap().catalogue;
        let folder = root.join(&plan.folder);
        let (values, problems) = crate::settings::load_values(&folder.join("config"), &catalogue);
        assert!(problems.is_empty(), "{problems:?}");
        for (key, value) in &template.settings {
            if plan.saved().any(|setting| &setting.key == key) {
                assert_eq!(values.get(key), Some(value), "{key}");
            }
        }
        fs::remove_dir_all(&folder).unwrap();
    }
    // The 2D top-down template's code is built without Opus, so its game's cook writes none.
    let answers = answers_for_template(&game.data, "2d_top_down", "Kite Field");
    let plan = game.plan(&answers).unwrap();
    game.create(&answers, "test").unwrap();
    let audio =
        fs::read_to_string(root.join(&plan.folder).join("config/audio-engine.ron")).unwrap();
    assert!(
        audio.contains("snd.cook_opus") && audio.contains("false"),
        "{audio}"
    );
    // Its pixel art cooks with exact texels (APIPE-35).
    let cook =
        fs::read_to_string(root.join(&plan.folder).join("config/asset-pipeline.ron")).unwrap();
    assert!(
        cook.contains("cook.color_images") && cook.contains("exact"),
        "{cook}"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&starter);
}

#[test]
fn a_starter_manifest_loses_its_workspace() {
    let read = super::templates::starter_manifest(&starter_manifest_at(
        "0123456789abcdef0123456789abcdef01234567",
    ));
    assert!(!read.text.contains("[workspace"), "{}", read.text);
    assert!(!read.text.contains("[profile"), "{}", read.text);
    assert!(!read.text.contains("Every engine crate"), "{}", read.text);
    assert!(
        read.text.ends_with("path = \"src/main.rs\"\n"),
        "{}",
        read.text
    );
    assert_eq!(read.lean, ["euc_client", "euc_input"]);
    assert_eq!(
        read.features,
        [("euc_input".to_string(), "\"devices\"".to_string())]
    );
}

#[test]
fn pin_manifest_keeps_features() {
    let engine_manifest = fs::read_to_string(engine_root().join("engine/Cargo.toml")).unwrap();
    let engine = EngineRef::new(ENGINE_GIT, "0123456789abcdef0123456789abcdef01234567").unwrap();
    let crate_toml = "[package]\nname = \"kite\"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\npublish.workspace = true\n\n[dependencies]\neuc_client = { workspace = true, features = [\"default\"] }\neuc_kernel.workspace = true\n\n[dev-dependencies]\neuc_audio_codec = { workspace = true }\n\n[build-dependencies.euc_math]\nworkspace = true\n";
    let pinned = pin_manifest(crate_toml, &engine, &engine_manifest).unwrap();
    assert!(
        pinned.starts_with("[package]\nname = \"kite\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.99\"\npublish = false\n"),
        "{pinned}"
    );
    assert!(!pinned.contains("license"), "{pinned}");
    // The crate's own lines stay as written, features included.
    assert!(pinned.contains("\neuc_client = { workspace = true, features = [\"default\"] }\n"));
    assert!(pinned.contains("\n[dev-dependencies]\neuc_audio_codec = { workspace = true }\n"));
    let rev = &engine.rev;
    for (name, lean) in [
        ("euc_audio_codec", true),
        ("euc_client", true),
        ("euc_kernel", false),
        ("euc_math", false),
    ] {
        let features = if lean {
            ", default-features = false"
        } else {
            ""
        };
        let line = format!("{name} = {{ git = \"{ENGINE_GIT}\", rev = \"{rev}\"{features} }}\n");
        assert!(pinned.contains(&line), "{line}: {pinned}");
    }
    // A workspace dependency the engine has no crate for is refused, not pinned to the engine.
    let foreign =
        "[package]\nname = \"kite\"\n\n[dev-dependencies]\nserde = { workspace = true }\n";
    let err = pin_manifest(foreign, &engine, &engine_manifest).unwrap_err();
    assert!(err.contains("serde"), "{err}");
}

#[test]
fn non_template_games_keep_default_features() {
    let root = temp_project("defaults");
    let rev = commit_all(&root);
    let game = NewGame::load(&root).unwrap();
    let engine = EngineRef::new(ENGINE_GIT, &rev).unwrap();
    let engine_manifest = fs::read_to_string(root.join("engine/Cargo.toml")).unwrap();
    let out = outside(&root, "out");
    let client = "euc_client = { workspace = true, features = [\"default\"] }\n";
    for answers in [
        Answers::new("Night Kerb"),
        Answers::new("Paper Boats")
            .choose("dimension", &["2d"])
            .choose("camera", &["side_scrolling"]),
    ] {
        let plan = game.plan(&answers).unwrap();
        assert!(plan.template.source.is_none());
        // What the scaffold wrote before MCP-18: every crate a bare workspace line.
        let before = cargo_toml(&plan, &[]);
        assert!(before.contains("euc_client = { workspace = true }\n"));
        let created = game.create(&answers, "test").unwrap();
        let written =
            fs::read_to_string(root.join(&created.plan.folder).join("Cargo.toml")).unwrap();
        assert_eq!(
            written,
            before.replace("euc_client = { workspace = true }\n", client)
        );
        let repository = out.join(&plan.slug);
        game.create_repository(&answers, "test", &repository, &engine)
            .unwrap();
        let written = fs::read_to_string(repository.join("Cargo.toml")).unwrap();
        let expected = pin_manifest(&before, &engine, &engine_manifest).unwrap();
        let others = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|line| !line.starts_with("euc_client "))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(others(&written), others(&expected));
        assert!(written.contains(client), "{written}");
        assert!(written.contains(&format!("euc_client = {{ git = \"{ENGINE_GIT}\", rev = \"{rev}\", default-features = false }}\n")), "{written}");
        fs::remove_dir_all(root.join(&created.plan.folder)).unwrap();
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&out);
}

#[test]
fn the_games_root_package_is_sorted_into_the_lock_by_its_new_name() {
    let lock = "# This file is automatically @generated by Cargo.\nversion = 4\n\n[[package]]\nname = \"apple\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"quote_run\"\nversion = \"0.1.0\"\ndependencies = [\n \"apple\",\n \"zebra\",\n]\n\n[[package]]\nname = \"quote\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"zebra\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    let sorted = templates::sort_root_package(lock, "quote_run");
    let names: Vec<&str> = sorted
        .lines()
        .filter_map(|line| line.strip_prefix("name = "))
        .collect();
    assert_eq!(
        names,
        ["\"apple\"", "\"quote\"", "\"quote_run\"", "\"zebra\""]
    );
    assert_eq!(sorted.len(), lock.len());
    assert!(sorted.starts_with("# This file is automatically @generated by Cargo.\nversion = 4\n\n[[package]]\nname = \"apple\""));
    assert!(
        sorted.ends_with("source = \"registry+https://github.com/rust-lang/crates.io-index\"\n")
    );
    assert!(!sorted.contains("\n\n\n"));
    // Last, and already in place: unchanged.
    let last = templates::sort_root_package(lock, "zz_game");
    assert_eq!(last, lock);
    let moved_last = templates::sort_root_package(&lock.replace("quote_run", "zz_game"), "zz_game");
    assert!(moved_last.ends_with("name = \"zz_game\"\nversion = \"0.1.0\"\ndependencies = [\n \"apple\",\n \"zebra\",\n]\n"), "{moved_last}");
    assert_eq!(
        templates::sort_root_package(&moved_last, "zz_game"),
        moved_last
    );
}

/// `git mktree` in `dir` from `entries` (`mode type id\tname` lines): a tree git's own commands
/// would never build, such as one with an entry named `..`.
fn mktree(dir: &Path, entries: &[String]) -> String {
    use std::io::Write;
    let mut child = std::process::Command::new("git")
        .args(["mktree", "--missing"])
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = entries.join("\n");
    input.push('\n');
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "git mktree: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Gives starter `dir` a second commit whose `src` tree also holds `..` → `..` → `escaped.rs`,
/// listed as `src/../../escaped.rs`. Returns the commit.
fn crafted_starter_commit(dir: &Path) -> String {
    let blob = |text: &str| {
        let path = dir.join("blob.tmp");
        fs::write(&path, text).unwrap();
        let id = git(dir, &["hash-object", "-w", "blob.tmp"]);
        fs::remove_file(&path).unwrap();
        id
    };
    let escaped = blob("// written outside the game's folder\n");
    let inner = mktree(dir, &[format!("100644 blob {escaped}\tescaped.rs")]);
    let outer = mktree(dir, &[format!("040000 tree {inner}\t..")]);
    let mut src = vec![format!("040000 tree {outer}\t..")];
    for line in git(dir, &["ls-tree", "HEAD:src"]).lines() {
        src.push(line.to_string());
    }
    let src = mktree(dir, &src);
    let mut root: Vec<String> = git(dir, &["ls-tree", "HEAD"])
        .lines()
        .filter(|line| !line.ends_with("\tsrc"))
        .map(str::to_string)
        .collect();
    root.push(format!("040000 tree {src}\tsrc"));
    let root = mktree(dir, &root);
    let commit = git(dir, &["commit-tree", &root, "-p", "HEAD", "-m", "crafted"]);
    git(dir, &["update-ref", "refs/heads/crafted", &commit]);
    commit
}

#[test]
fn a_starter_path_that_leaves_the_games_folder_is_refused_with_nothing_written() {
    let root = temp_project("starter_escape");
    let engine_rev = commit_all(&root);
    let (starter, _) = starter_fixture(&root, &engine_rev);
    let crafted = crafted_starter_commit(&starter);
    assert!(git(&starter, &["ls-tree", "-r", "--name-only", &crafted])
        .lines()
        .any(|path| path == "src/../../escaped.rs"));
    let game = with_starter(&root, &starter, &crafted, &engine_rev);
    let answers = answers_for_template(&game.data, STARTER, "Kite Field");
    let folder = root.join(game.plan(&answers).unwrap().folder);
    let escaped = folder.join("src/../../escaped.rs");
    // Fetched: git's object checks refuse the tree.
    let err = game.create(&answers, "test").unwrap_err().to_string();
    assert!(err.contains("could not be fetched"), "{err}");
    assert!(!folder.exists() && !escaped.exists(), "{err}");
    // Already in the cache by some other way: the starter's own check refuses the path.
    let cache = root.join(TEMPLATE_CACHE).join(format!("{STARTER}.git"));
    fs::create_dir_all(&cache).unwrap();
    git(&cache, &["init", "-q", "--bare"]);
    git(
        &cache,
        &["fetch", "-q", "--no-tags", &file_url(&starter), "crafted"],
    );
    let err = game.create(&answers, "test").unwrap_err().to_string();
    assert!(
        err.contains("\"src/../../escaped.rs\"") && err.contains("outside the game's folder"),
        "{err}"
    );
    assert!(!folder.exists() && !escaped.exists(), "{err}");
    let _ = fs::remove_dir_all(&starter);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_starter_file_with_a_name_past_ascii_is_copied() {
    let root = temp_project("starter_unicode");
    let engine_rev = commit_all(&root);
    let (starter, _) = starter_fixture(&root, &engine_rev);
    fs::write(starter.join("content/café.txt"), "crème\n").unwrap();
    git(&starter, &["add", "-A"]);
    git(&starter, &["commit", "-q", "-m", "unicode"]);
    let rev = git(&starter, &["rev-parse", "HEAD"]);
    let game = with_starter(&root, &starter, &rev, &engine_rev);
    let answers = answers_for_template(&game.data, STARTER, "Kite Field");
    let made = game.create(&answers, "test").unwrap();
    let copied = root.join(&made.plan.folder).join("content/café.txt");
    assert_eq!(fs::read_to_string(&copied).unwrap(), "crème\n");
    let _ = fs::remove_dir_all(&starter);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_starter_file_that_is_not_text_is_copied_as_it_is() {
    let root = temp_project("starter_binary");
    let engine_rev = commit_all(&root);
    let (starter, _) = starter_fixture(&root, &engine_rev);
    // A font beside an example: bytes that are not UTF-8, holding a placeholder's spelling,
    // which is left as it is.
    let mut font = vec![0x00, 0x01, 0xff, 0xfe, 0x80];
    font.extend_from_slice(b"template_2d_top_down");
    fs::create_dir_all(starter.join("examples/fonts")).unwrap();
    fs::write(starter.join("examples/fonts/ui.ttf"), &font).unwrap();
    git(&starter, &["add", "-A"]);
    git(&starter, &["commit", "-q", "-m", "font"]);
    let rev = git(&starter, &["rev-parse", "HEAD"]);
    let game = with_starter(&root, &starter, &rev, &engine_rev);
    let answers = answers_for_template(&game.data, STARTER, "Kite Field");
    let made = game.create(&answers, "test").unwrap();
    let copied = root.join(&made.plan.folder).join("examples/fonts/ui.ttf");
    assert_eq!(fs::read(&copied).unwrap(), font);
    let listed = format!("{}/examples/fonts/ui.ttf", made.plan.folder);
    assert!(made.files.contains(&listed), "{:?}", made.files);
    let _ = fs::remove_dir_all(&starter);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn starter_paths_must_stay_in_the_folder() {
    for good in [
        "Cargo.toml",
        "src/lib.rs",
        "content/a b/c.png",
        "src/.gitkeep",
        "src/x.github",
    ] {
        assert!(templates::safe_starter_path(good), "{good}");
    }
    for bad in [
        "",
        "/etc/passwd",
        "src/../evil",
        "src/./lib.rs",
        "src//lib.rs",
        "src/",
        "..",
        ".git/hooks/pre-commit",
        "src/.GIT/config",
        "src\\..\\evil",
        "C:/evil",
        // The names git refuses because a file system reads them as `.git`.
        ".git./config",
        ".git /config",
        "src/GIT~1/config",
        "src/git~1",
        ".g\u{200c}it/config",
        "\u{feff}.GIT/hooks/pre-commit",
        "src/name.",
        "src/name ",
    ] {
        assert!(!templates::safe_starter_path(bad), "{bad:?}");
    }
}

/// KERN-23: a scaffolded game whose `config/runtime-kernel.ron` sets `kernel.tick_rate: 60`
/// runs Play at 60 Hz. The program reads its config folder as below; this runs the same calls.
#[test]
fn a_game_saving_a_tick_rate_plays_at_it() {
    use euc_kernel::pie::{PieArgs, PieGame, PieMode};
    use euc_kernel::{App, AppDesc, JobMode};

    let root = temp_project("tick_rate");
    let game = NewGame::load(&root).unwrap();
    let answers = Answers {
        name: "Rooftop Run".into(),
        ..Answers::default()
    };
    game.create(&answers, "test").unwrap();
    let folder = root.join("engine/games/rooftop-run");
    let program = fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(
        program.contains("PieGame::new(NAME, kernel.tick_rate)"),
        "{program}"
    );
    // The studio saves the row as `settings_set` does.
    let catalogue = crate::settings::load_catalogue(&root).unwrap().catalogue;
    let config = folder.join("config");
    crate::settings::save_value(
        &config,
        &catalogue,
        "kernel.tick_rate",
        Some(SettingValue::Int(60)),
    )
    .unwrap();
    assert!(config.join(euc_kernel::KERNEL_CONFIG_FILE).is_file());

    // Simulate, with session settings from Play's flags.
    let flags = [
        "--pie",
        "--pie-mode",
        "simulate",
        "--pie-setting",
        "kernel.deterministic=true",
        // Play passes every Session setting; another module's is left to it (review A-S1).
        "--pie-setting",
        "net.lag_ms=80",
    ];
    let (play, _) = PieArgs::take(flags.iter().map(|s| s.to_string())).unwrap();
    let play = play.unwrap();
    assert_eq!(play.mode, PieMode::Simulate);
    let kernel = AppDesc::from_game_config(&config, &play.settings).unwrap();
    assert_eq!(kernel.tick_rate, 60);
    let hello = PieGame::new("Rooftop Run", kernel.tick_rate).hello(&play, false);
    assert_eq!(hello.tick_hz, Some(60));
    let app = App::new(kernel).unwrap();
    assert_eq!(app.clock().tick_rate(), 60);
    assert!(matches!(app.jobs().mode(), JobMode::Deterministic { .. }));
    let _ = fs::remove_dir_all(root);
}

fn euc_knowledge_lint_files() -> &'static [(&'static str, &'static str)] {
    super::scaffold::LINT_FILES
}
