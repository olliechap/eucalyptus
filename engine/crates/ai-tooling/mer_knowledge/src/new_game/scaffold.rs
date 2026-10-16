//! Writing a planned game: its crate, manifest, settings, design notes and workspace entry.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mer_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

use super::plan::{Answers, Plan};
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
}

/// A game that was made.
#[derive(Clone, Debug)]
pub struct Created {
    pub plan: Plan,
    pub manifest: GameManifest,
    /// Files written or changed, relative to the project root.
    pub files: Vec<String>,
}

/// The engine-improvements note every game starts with, as two-up's.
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
        write("README.md".into(), self.readme(plan, manifest))?;
        let header = format!(
            "{} was made in the new-game flow ({}). The studio and the games_* tools read this file.\nSettings the engine reads are saved in config/; `waiting` lists the ones it does not read yet.\n",
            plan.name,
            super::DATA_FILE
        );
        let body = mer_reflect::to_ron(manifest)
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
            "# {}\n\n`{}` is a game plugin. It loads and does nothing else yet.\n\nMade with the new-game questions on {}.",
            plan.name, plan.crate_name, manifest.created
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
            "\n## Template\n\n{}: {}. Its starter code arrives with {}. Until then the game has no gameplay code.\n",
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
            "\nPlayers start at the {} quality preset.\n\n## Design\n\nThe design notes in `docs/` are all Open. Do not invent past them, and do not mark a section Decided; a person does that.\n\nFrom `engine/`:\n\n```bash\ncargo test -p {}\n```\n",
            plan.preset, plan.crate_name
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
    out.push_str("\n[lints.rust]\nunsafe_code = \"forbid\"\n");
    out
}

/// The game's plugin: it loads and does nothing yet, like two-up's.
pub fn lib_rs(plan: &Plan) -> String {
    format!(
        r#"//! {name} plugin. It loads and does nothing else yet.
//!
//! The design notes are in `docs/`, all Open. The answers it was made with are in `game.ron`.

#![forbid(unsafe_code)]

/// Plugin entry. `build` registers the name and adds no game state.
pub struct {plugin};

impl mer_kernel::EnginePlugin for {plugin} {{
    fn name(&self) -> &'static str {{
        "{slug}"
    }}

    fn build(&self, _app: &mut mer_kernel::App) {{}}
}}

#[cfg(test)]
mod tests {{
    use super::*;
    use mer_kernel::{{App, AppDesc}};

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
        name = plan.name,
        plugin = plan.plugin,
        slug = plan.slug,
    )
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

/// Reads `engine/games/<game>/game.ron`. `None` when the game has none, as two-up.
pub fn load_manifest(root: &Path, game: &str) -> Option<Result<GameManifest, String>> {
    let path: PathBuf = root.join(GAMES_DIR).join(game).join(MANIFEST_FILE);
    let text = fs::read_to_string(&path).ok()?;
    Some(mer_reflect::from_ron(&text).map_err(|err| err.to_string()))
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
        let text = "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/two-up\",\n]\n\n[x]\n";
        let added = with_member(text, "sky-pool").unwrap();
        assert_eq!(
            added,
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/two-up\",\n    \"games/sky-pool\",\n]\n\n[x]\n"
        );
        assert_eq!(with_member(&added, "sky-pool").unwrap(), added);
        let no_games = "[workspace]\nmembers = [\n    \"xtask\",\n]\n";
        assert_eq!(
            with_member(no_games, "a").unwrap(),
            "[workspace]\nmembers = [\n    \"xtask\",\n    \"games/a\",\n]\n"
        );
        assert!(with_member("[package]\n", "a").is_err());
    }
}
