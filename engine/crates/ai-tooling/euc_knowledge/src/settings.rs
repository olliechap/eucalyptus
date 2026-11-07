//! The settings catalogue on disk: each module's `<module>.settings.ron` beside its spec, and the
//! values a game or the project saves in its `config/` folder.
//!
//! The format is [`euc_reflect::settings`], and the files are read and written by
//! [`euc_reflect::settings::files`], re-exported here (REFL-09). This module checks the whole
//! project ([`check_project`]) against the module specs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::settings::{Problem, Scope, Tier, Values};

pub use euc_reflect::settings::files::{
    config_dir, games, load_catalogue, load_values, save_value, LoadedCatalogue, GAMES_DIR,
    PROJECT_CONFIG_DIR, SETTINGS_SUFFIX,
};

use crate::modules::{load_modules, ModuleSpec};

/// The settings file for `spec`: `docs/game-engine/modules/<group>/<name>.settings.ron`.
pub fn settings_path(spec: &ModuleSpec) -> PathBuf {
    spec.path
        .with_file_name(format!("{}{SETTINGS_SUFFIX}", spec.name))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    /// A one-module project in a temporary folder: `net-demo` owns `euc_net_demo`, declares
    /// two live `Session` settings, and its crate's source names only the first.
    fn session_project() -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_session_check_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let specs = root.join("docs/game-engine/modules/networking");
        fs::create_dir_all(&specs).unwrap();
        fs::write(
            specs.join("net-demo.md"),
            "# Net demo (`euc_net_demo`)\n\n| Field | Value |\n|---|---|\n| Crate(s) | `euc_net_demo` |\n\n## What to build\n",
        )
        .unwrap();
        let setting = |key: &str| {
            format!(
                "(key: \"{key}\", name: \"N\", help: \"H.\", kind: Toggle, default: false, scope: Session, phase: 3, live: true, spec: \"What to build\")"
            )
        };
        fs::write(
            specs.join("net-demo.settings.ron"),
            format!(
                "(module: \"net-demo\", prefixes: [\"demo.\"], settings: [{}, {}])",
                setting("demo.read"),
                setting("demo.unread")
            ),
        )
        .unwrap();
        let src = root.join("engine/crates/networking/euc_net_demo/src");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("lib.rs"),
            "pub const READ: &str = \"demo.read\";\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn a_live_session_setting_needs_a_crate_that_reads_it() {
        // REFL-10: no blanket refusal of live `Session` settings; the usual rule applies.
        let root = session_project();
        let problems = check_project(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
        let about = |key: &str| -> Vec<String> {
            problems
                .iter()
                .filter(|p| p.key.as_deref() == Some(key))
                .map(|p| p.message.clone())
                .collect()
        };
        assert_eq!(about("demo.read"), Vec::<String>::new());
        let unread = about("demo.unread");
        assert_eq!(unread.len(), 1, "{unread:?}");
        assert!(unread[0].contains("no source file"), "{unread:?}");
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
}
