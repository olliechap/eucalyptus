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
}

/// A game that was made.
#[derive(Clone, Debug)]
pub struct Created {
    pub plan: Plan,
    pub manifest: GameManifest,
    /// Files written or changed, relative to the project root.
    pub files: Vec<String>,
}

/// The README's first line says the plugin does nothing; it goes once the game has code.
const DOES_NOTHING_YET: &str = " It loads and does nothing else yet.";
/// The README's template section says when starter code arrives, from this text up to and
/// including [`NO_GAMEPLAY_CODE`]; it goes once the game has code.
const STARTER_ARRIVES: &str = " Its starter code arrives with ";
const NO_GAMEPLAY_CODE: &str = " Until then the game has no gameplay code.";
/// The README's design line; it changes once a person marks a design note Decided.
const ALL_OPEN: &str = "The design notes in `docs/` are all Open. Do not invent past them, and do not mark a section Decided; a person does that.";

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
        let manifest = self.manifest(&plan, author);
        let written = self.write_game(&plan, &manifest).and_then(|mut files| {
            add_member(&self.root.join(WORKSPACE_MANIFEST), &plan.slug)?;
            files.push(WORKSPACE_MANIFEST.to_string());
            Ok(files)
        });
        match written {
            Ok(files) => Ok(Created {
                plan,
                manifest,
                files,
            }),
            Err(err) => {
                let _ = fs::remove_dir_all(&folder);
                Err(err)
            }
        }
    }

    fn manifest(&self, plan: &Plan, author: &str) -> GameManifest {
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
        }
    }

    /// Writes everything inside the game's folder. Returns the files, relative to the root.
    fn write_game(
        &self,
        plan: &Plan,
        manifest: &GameManifest,
    ) -> Result<Vec<String>, NewGameError> {
        let mut files = Vec::new();
        let mut write = |relative: String, text: String| -> Result<(), NewGameError> {
            let path = self.root.join(&plan.folder).join(&relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| NewGameError::io(parent, err))?;
            }
            fs::write(&path, text).map_err(|err| NewGameError::io(&path, err))?;
            files.push(format!("{}/{relative}", plan.folder));
            Ok(())
        };
        write("Cargo.toml".into(), cargo_toml(plan))?;
        write("src/lib.rs".into(), lib_rs(plan))?;
        write("src/main.rs".into(), main_rs(plan))?;
        write("README.md".into(), self.readme(plan, manifest))?;
        let header = format!(
            "{} was made in the new-game flow ({}). The studio and the games_* tools read this file.\nSettings the engine reads are saved in config/; `waiting` lists the ones it does not read yet.\n",
            plan.name,
            super::DATA_FILE
        );
        let body = euc_reflect::to_ron(manifest)
            .map_err(|err| NewGameError::Data(format!("game.ron does not write: {err}")))?;
        write(
            MANIFEST_FILE.into(),
            format!("{}{body}\n", comment(&header)),
        )?;
        write("content/.gitkeep".into(), String::new())?;
        for (file, title) in &self.data.design_docs {
            write(format!("docs/{file}"), self.design_doc(plan, file, title))?;
        }
        write(
            "docs/engine-improvements.md".into(),
            ENGINE_IMPROVEMENTS.to_string(),
        )?;
        let config = self.root.join(&plan.folder).join("config");
        let mut saved = Vec::new();
        for setting in plan.saved() {
            let path = save_value(
                &config,
                &self.catalogue,
                &setting.key,
                Some(setting.value.clone()),
            )
            .map_err(|err| NewGameError::io(&config, err))?;
            let relative = format!(
                "{}/config/{}",
                plan.folder,
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
            );
            if !saved.contains(&relative) {
                saved.push(relative);
            }
        }
        if saved.is_empty() {
            write("config/.gitkeep".into(), String::new())?;
        }
        files.extend(saved);
        Ok(files)
    }

    fn readme(&self, plan: &Plan, manifest: &GameManifest) -> String {
        let mut out = format!(
            "# {}\n\n`{}` is a game plugin with a program, `{}`, that the studio's Play runs.{DOES_NOTHING_YET}\n\nMade with the new-game questions on {}.",
            plan.name, plan.crate_name, plan.slug, manifest.created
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
        out.push_str(&format!(
            "\n## Template\n\n{}: {}.{STARTER_ARRIVES}{}.{NO_GAMEPLAY_CODE}\n",
            plan.template.name,
            plan.template.starter.trim_end_matches('.'),
            plan.template.arrives
        ));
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
            "\nPlayers start at the {} quality preset.\n\n## Play\n\n{}\n\n## Design\n\n{ALL_OPEN}\n\nFrom `engine/`:\n\n```bash\ncargo test -p {}\ncargo run -p {}\ncargo run -p {} -- --pie --pie-mode simulate\n```\n\nThe second opens the game's window; after `--`, `--size 1280x720` keeps it at that size, `--silent` plays no sound, and `--shot PATH` saves one settled screenshot as a PNG and quits. The third runs the game as Play's Simulate does. Type `step 10`, `resume`, `pause`, `status` or `stop`.\n",
            plan.preset,
            play_text(plan),
            plan.crate_name,
            plan.crate_name,
            plan.crate_name
        ));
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

/// The game crate's manifest: the engine crates its modules need, nothing else.
pub fn cargo_toml(plan: &Plan) -> String {
    let mut out = format!(
        "[package]\nname = \"{}\"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\npublish.workspace = true\n\n[dependencies]\n",
        plan.crate_name
    );
    for name in &plan.crates {
        out.push_str(&format!("{name} = {{ workspace = true }}\n"));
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
    let shows = if two_d {
        "an empty pixel canvas"
    } else {
        "an empty lit scene"
    };
    format!(
        "The game's program is `src/main.rs`, `{}`. Run with no flags, it opens the game's window through the engine's game client, `euc_client`, which shows {shows} until the game draws its own; Esc closes it. It loads its content through the client's `Content`: from `content/` under cargo, from the cook's `content.mpak` when packaged, or from the package or folder `{}_CONTENT` names. The studio's Play builds it and runs it through the engine's Play adapter, `euc_kernel::pie::PieGame`: Standalone opens the same window, and Simulate runs the plugin's app with no window at a fixed tick, which Play pauses, steps and stops.",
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

/// Opens the game's window and runs it until the player closes it.
fn window(args: &ClientArgs) -> Result<(), String> {{
    let mut desc = {client};
    desc.input = {scene}::input();
    desc.content = Some(euc_client::content_source(CONTENT_VAR, DEV_CONTENT));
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
    let result = match &play {{
        Some(play) => {{
            let desc = AppDesc::default();
            let game = PieGame::new(NAME, desc.tick_rate);
            game.run_with_window(play, || window(&args), |_| app(desc))
        }}
        None => window(&args),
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
    let mut progress = GameProgress {
        has_code,
        ..GameProgress::default()
    };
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
