//! The settings catalogue on disk (REFL-09): each module's `<module>.settings.ron` beside its spec,
//! and the values a game or the project saves in its `config/` folder. It finds the files, reads
//! them and writes changed values back. Compiled with the `project-files` feature, for tools only;
//! a packaged game has no `docs/` folder. `euc_knowledge` re-exports it and adds the project
//! check, which needs the module specs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Catalogue, ModuleSettings, Problem, Scope, SettingValue, Values};

/// Where module specs live, relative to the project root.
pub const MODULES_DIR: &str = "docs/game-engine/modules";

/// The suffix of a module's settings file: `lighting-gi.settings.ron`.
pub const SETTINGS_SUFFIX: &str = ".settings.ron";

/// Where games live, relative to the project root.
pub const GAMES_DIR: &str = "engine/games";

/// Where project-wide settings are saved, relative to the project root.
pub const PROJECT_CONFIG_DIR: &str = "config";

/// Every module's declared settings, with any file that would not read as a [`Problem`].
pub struct LoadedCatalogue {
    pub catalogue: Catalogue,
    /// Files that would not parse, and settings files without a spec.
    pub problems: Vec<Problem>,
}

/// Reads every `<module>.settings.ron` under `<root>/docs/game-engine/modules/`.
pub fn load_catalogue(root: &Path) -> io::Result<LoadedCatalogue> {
    let dir = root.join(MODULES_DIR);
    let mut modules = Vec::new();
    let mut problems = Vec::new();
    for group in sorted_dirs(&dir)? {
        let group_name = file_name(&group);
        for file in sorted_files(&group)? {
            let name = file_name(&file);
            let Some(stem) = name.strip_suffix(SETTINGS_SUFFIX) else {
                continue;
            };
            let mut report = |message: String| {
                problems.push(Problem {
                    module: stem.to_string(),
                    key: None,
                    message,
                })
            };
            if !group.join(format!("{stem}.md")).is_file() {
                report(format!("{name} has no spec beside it"));
            }
            match ModuleSettings::from_ron(&fs::read_to_string(&file)?) {
                Ok(mut module) => {
                    if module.module != stem {
                        report(format!("the file says module \"{}\"", module.module));
                    }
                    module.group = group_name.clone();
                    modules.push(module);
                }
                Err(err) => report(format!("{name} does not read: {err}")),
            }
        }
    }
    Ok(LoadedCatalogue {
        catalogue: Catalogue::new(modules),
        problems,
    })
}

/// A game's manifest, at the root of the game's folder or its own repository.
pub const GAME_MANIFEST: &str = "game.ron";

/// The game whose own repository `root` is (MCP-19): the `slug` of `root/game.ron` when the
/// manifest names the engine commit it builds against (`engine`), which only a game in a
/// repository of its own does. Its values live in `root/config/`.
pub fn own_game(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join(GAME_MANIFEST)).ok()?;
    let ron::Value::Map(map) = ron::from_str::<ron::Value>(&text).ok()? else {
        return None;
    };
    let field = |name: &str| map.get(&ron::Value::String(name.to_string()));
    match field("engine")? {
        ron::Value::Option(None) | ron::Value::Unit => return None,
        _ => {}
    }
    match field("slug")? {
        ron::Value::String(slug) if !slug.is_empty() => Some(slug.clone()),
        _ => None,
    }
}

/// The games of the project at `root`, sorted: game plugin crates under `engine/games/`, and the
/// game whose own repository `root` is ([`own_game`]).
pub fn games(root: &Path) -> Vec<String> {
    let mut games: Vec<String> = fs::read_dir(root.join(GAMES_DIR))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    games.extend(own_game(root));
    games.sort();
    games.dedup();
    games
}

/// Where `game`'s values are saved, relative to `root`: `config/` when `root` is the game's own
/// repository ([`own_game`]), `engine/games/<game>/config/` otherwise.
pub fn game_config_dir(root: &Path, game: &str) -> PathBuf {
    if own_game(root).as_deref() == Some(game) {
        PathBuf::from(PROJECT_CONFIG_DIR)
    } else {
        Path::new(GAMES_DIR).join(game).join("config")
    }
}

/// Where values of `scope` are saved, relative to the project root. Game settings need a game.
/// Studio settings live in the studio's own file and session settings are never saved.
pub fn config_dir(scope: Scope, game: Option<&str>) -> Option<PathBuf> {
    match (scope, game) {
        (Scope::Game, Some(game)) => Some(Path::new(GAMES_DIR).join(game).join("config")),
        (Scope::Project, _) => Some(PathBuf::from(PROJECT_CONFIG_DIR)),
        _ => None,
    }
}

/// Reads every `<module>.ron` directly inside `dir`. A missing folder is no values. A file that
/// does not read, or that holds another module's keys, is a problem; its other values still load.
/// A value that is not offered (`offered: false`, which only a player's first launch writes) is a
/// problem and is not loaded.
pub fn load_values(dir: &Path, catalogue: &Catalogue) -> (Values, Vec<Problem>) {
    let mut values = Values::new();
    let mut problems = Vec::new();
    let Ok(files) = sorted_files(dir) else {
        return (values, problems);
    };
    for file in files {
        if file.extension().and_then(|ext| ext.to_str()) != Some("ron") {
            continue;
        }
        let module = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        let parsed = fs::read_to_string(&file)
            .map_err(|err| err.to_string())
            .and_then(|text| Values::from_ron(&text));
        match parsed {
            Ok(mut found) => {
                let unoffered: Vec<(String, String)> = found
                    .iter()
                    .filter_map(|(key, value)| {
                        let err = catalogue.setting(key)?.settable(value).err()?;
                        Some((key.clone(), err))
                    })
                    .collect();
                for (key, message) in unoffered {
                    found.remove(&key);
                    problems.push(Problem {
                        module: module.clone(),
                        key: Some(key),
                        message,
                    });
                }
                for (key, _) in found.iter() {
                    if let Some(owner) = catalogue.owner(key)
                        && owner.module != module
                    {
                        problems.push(Problem {
                            module: module.clone(),
                            key: Some(key.clone()),
                            message: format!("belongs in {}.ron", owner.module),
                        });
                    }
                }
                values.extend(found);
            }
            Err(err) => problems.push(Problem {
                module: module.clone(),
                key: None,
                message: format!("{} does not read: {err}", file.display()),
            }),
        }
    }
    (values, problems)
}

/// Saves `key` in `dir/<module>.ron`, or removes it when `value` is `None`. Other values in the
/// file stay. A file left empty is deleted. Returns the file written.
pub fn save_value(
    dir: &Path,
    catalogue: &Catalogue,
    key: &str,
    value: Option<SettingValue>,
) -> io::Result<PathBuf> {
    let module = catalogue
        .owner(key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("no setting {key}")))?;
    let path = dir.join(format!("{}.ron", module.module));
    let mut values = match fs::read_to_string(&path) {
        Ok(text) => Values::from_ron(&text).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} does not read: {err}", path.display()),
            )
        })?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Values::new(),
        Err(err) => return Err(err),
    };
    match value {
        Some(value) => values.set(key, value),
        None => {
            values.remove(key);
        }
    }
    if values.is_empty() {
        match fs::remove_file(&path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        return Ok(path);
    }
    fs::create_dir_all(dir)?;
    let header = format!(
        "{} settings that differ from the engine's defaults.\nDeclared in {}/{}/{}{SETTINGS_SUFFIX}. The studio and the settings_set tool write this file.",
        module.module, MODULES_DIR, module.group, module.module
    );
    fs::write(&path, values.to_ron(&header))?;
    Ok(path)
}

fn sorted_dirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    Ok(dirs)
}

fn sorted_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILES: &str = r#"(
    module: "tilemap",
    prefixes: ["tile."],
    settings: [
        (
            key: "tile.animate",
            name: "Animate tiles",
            help: "Plays tile animations.",
            section: "Tiles",
            kind: Toggle,
            default: true,
            scope: Game,
            phase: 1,
            spec: "What to build",
        ),
    ],
    rules: [],
)"#;

    /// A project with one module's settings, and one settings file with no spec beside it.
    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_reflect_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let world = root.join(MODULES_DIR).join("world");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("tilemap.md"), "# Tilemap\n").unwrap();
        fs::write(world.join("tilemap.settings.ron"), TILES).unwrap();
        fs::write(world.join("orphan.settings.ron"), "(module: \"orphan\")").unwrap();
        root
    }

    #[test]
    fn reads_the_catalogue_and_reports_strays() {
        let root = project("catalogue");
        let loaded = load_catalogue(&root).unwrap();
        let module = loaded.catalogue.module("tilemap").unwrap();
        assert_eq!(module.group, "world");
        assert_eq!(loaded.problems.len(), 2, "{:?}", loaded.problems);
        assert!(
            loaded.problems[0].message.contains("no spec"),
            "{:?}",
            loaded.problems
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saves_and_removes_values_per_module() {
        let root = project("values");
        let catalogue = load_catalogue(&root).unwrap().catalogue;
        let dir = root.join(config_dir(Scope::Game, Some("demo")).unwrap());
        let path = save_value(
            &dir,
            &catalogue,
            "tile.animate",
            Some(SettingValue::Bool(false)),
        )
        .unwrap();
        assert_eq!(path, dir.join("tilemap.ron"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("// tilemap settings that differ from the engine's defaults."),
            "{text}"
        );
        assert!(text.contains("Declared in docs/game-engine/modules/world/tilemap.settings.ron"));
        let (values, problems) = load_values(&dir, &catalogue);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(values.get("tile.animate"), Some(&SettingValue::Bool(false)));
        assert!(save_value(&dir, &catalogue, "tile.nope", None).is_err());
        save_value(&dir, &catalogue, "tile.animate", None).unwrap();
        assert!(!path.exists(), "an empty file is removed");
        fs::write(dir.join("not-a-module.ron"), "{\"x\": ").unwrap();
        let (_, problems) = load_values(&dir, &catalogue);
        assert_eq!(problems.len(), 1);
        assert_eq!(config_dir(Scope::Session, None), None);
        let _ = fs::remove_dir_all(&root);
    }

    /// TELE-14: a game file never sets a value that is not offered (`telemetry.consent`'s
    /// `unasked`); the loader reports it and leaves it out.
    #[test]
    fn a_saved_value_that_is_not_offered_is_not_loaded() {
        let module = ModuleSettings::from_ron(include_str!(
            "../../../../../../docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron"
        ))
        .unwrap();
        let catalogue = Catalogue::new(vec![module]);
        let dir =
            std::env::temp_dir().join(format!("euc_reflect_unoffered_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("telemetry-liveops.ron"),
            r#"{ "telemetry.consent": "unasked", "telemetry.batch_s": 60 }"#,
        )
        .unwrap();
        let (values, problems) = load_values(&dir, &catalogue);
        assert_eq!(values.get("telemetry.consent"), None);
        assert_eq!(
            values.get("telemetry.batch_s"),
            Some(&SettingValue::Int(60))
        );
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].message.contains("never offered"),
            "{problems:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
