//! The settings catalogue on disk: each module's `<module>.settings.ron` beside its spec, and the
//! values a game or the project saves in its `config/` folder.
//!
//! The format is [`euc_reflect::settings`]; this module finds the files, reads them, writes
//! changed values back, and checks the whole project ([`check_project`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::settings::{
    Catalogue, ModuleSettings, Problem, Scope, SettingValue, Tier, Values,
};

use crate::modules::{load_modules, ModuleSpec, MODULES_DIR};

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

/// The settings file for `spec`: `docs/game-engine/modules/<group>/<name>.settings.ron`.
pub fn settings_path(spec: &ModuleSpec) -> PathBuf {
    spec.path
        .with_file_name(format!("{}{SETTINGS_SUFFIX}", spec.name))
}

/// Game plugin crates under `engine/games/`, sorted.
pub fn games(root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(root.join(GAMES_DIR)) else {
        return Vec::new();
    };
    let mut games: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    games.sort();
    games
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
            Ok(found) => {
                for (key, _) in found.iter() {
                    if let Some(owner) = catalogue.owner(key) {
                        if owner.module != module {
                            problems.push(Problem {
                                module: module.clone(),
                                key: Some(key.clone()),
                                message: format!("belongs in {}.ron", owner.module),
                            });
                        }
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

/// Everything wrong with the project's settings: files that do not read, declarations that
/// break the catalogue's checks, a spec heading a setting cites that the spec lacks, a spec
/// with no settings file, a preset whose defaults break a rule, a live setting no crate of its
/// module reads, saved values that do not fit their declarations, and the new-game questions
/// file ([`crate::new_game::check`]).
pub fn check_project(root: &Path) -> io::Result<Vec<Problem>> {
    let loaded = load_catalogue(root)?;
    let catalogue = &loaded.catalogue;
    let mut problems = loaded.problems;
    problems.extend(catalogue.problems());
    let specs = load_modules(root)?;
    for spec in &specs {
        let Some(module) = catalogue.module(&spec.name) else {
            problems.push(Problem {
                module: spec.name.clone(),
                key: None,
                message: format!("{} is missing", settings_path(spec).display()),
            });
            continue;
        };
        for setting in &module.settings {
            if !spec.headings.iter().any(|heading| heading == &setting.spec) {
                problems.push(Problem {
                    module: spec.name.clone(),
                    key: Some(setting.key.clone()),
                    message: format!("the spec has no heading \"{}\"", setting.spec),
                });
            }
            if setting.live && !crates_mention(root, &spec.crates, &setting.key) {
                problems.push(Problem {
                    module: spec.name.clone(),
                    key: Some(setting.key.clone()),
                    message: format!(
                        "is live, but no source file in {} names it",
                        spec.crates.join(", ")
                    ),
                });
            }
        }
    }
    for tier in Tier::ALL {
        let resolved = catalogue.resolve(&Values::new(), Some(tier));
        for violation in catalogue.violations(&resolved) {
            problems.push(Problem {
                module: violation.module,
                key: None,
                message: if violation.rule.when.keys().is_empty() {
                    format!(
                        "at the {} preset the defaults break a rule: not {}",
                        tier.as_str(),
                        violation.then
                    )
                } else {
                    format!(
                        "at the {} preset the defaults break a rule: {} but not {}",
                        tier.as_str(),
                        violation.when,
                        violation.then
                    )
                },
            });
        }
    }
    problems.extend(crate::new_game::check(root, catalogue, &specs));
    let mut saved = vec![(Scope::Project, None)];
    saved.extend(
        games(root)
            .into_iter()
            .map(|game| (Scope::Game, Some(game))),
    );
    for (scope, game) in saved {
        let Some(dir) = config_dir(scope, game.as_deref()) else {
            continue;
        };
        let (values, file_problems) = load_values(&root.join(&dir), catalogue);
        problems.extend(file_problems);
        for mut problem in catalogue.value_problems(&values, scope) {
            problem.message = format!("{} in {}", problem.message, dir.display());
            problems.push(problem);
        }
    }
    Ok(problems)
}

/// True when a `.rs` file of one of `crates` contains `"key"`.
fn crates_mention(root: &Path, crates: &[String], key: &str) -> bool {
    let needle = format!("\"{key}\"");
    let Ok(groups) = sorted_dirs(&root.join("engine/crates")) else {
        return false;
    };
    groups.iter().any(|group| {
        crates
            .iter()
            .any(|name| any_file_contains(&group.join(name).join("src"), &needle))
    })
}

fn any_file_contains(dir: &Path, needle: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.filter_map(|entry| entry.ok()).any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            any_file_contains(&path, needle)
        } else {
            path.extension().and_then(|ext| ext.to_str()) == Some("rs")
                && fs::read_to_string(&path).is_ok_and(|text| text.contains(needle))
        }
    })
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

    fn engine_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    #[test]
    fn the_engine_settings_catalogue_is_sound() {
        let root = engine_root();
        let problems = check_project(&root).unwrap();
        let listed: Vec<String> = problems.iter().map(ToString::to_string).collect();
        assert!(
            problems.is_empty(),
            "{} settings problems:\n{}",
            problems.len(),
            listed.join("\n")
        );
        let loaded = load_catalogue(&root).unwrap();
        assert!(loaded.catalogue.len() >= 100, "{}", loaded.catalogue.len());
    }

    #[test]
    fn saves_and_removes_values_per_module() {
        let root = engine_root();
        let catalogue = load_catalogue(&root).unwrap().catalogue;
        let Some((module, setting)) = catalogue
            .settings()
            .find(|(_, setting)| setting.scope == Scope::Game)
            .map(|(module, setting)| (module.module.clone(), setting.clone()))
        else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("euc_settings_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = save_value(
            &dir,
            &catalogue,
            &setting.key,
            Some(setting.default.clone()),
        )
        .unwrap();
        assert_eq!(path, dir.join(format!("{module}.ron")));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("// "), "{text}");
        let (values, problems) = load_values(&dir, &catalogue);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(values.get(&setting.key), Some(&setting.default));
        save_value(&dir, &catalogue, &setting.key, None).unwrap();
        assert!(!path.exists(), "an empty file is removed");
        fs::write(dir.join("not-a-module.ron"), "{\"x\": ").unwrap();
        let (_, problems) = load_values(&dir, &catalogue);
        assert_eq!(problems.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
