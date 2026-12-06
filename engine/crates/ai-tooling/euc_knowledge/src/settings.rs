//! The settings catalogue on disk: each module's `<module>.settings.ron` beside its spec, and the
//! values a game or the project saves in its `config/` folder.
//!
//! The format is [`euc_reflect::settings`], and the files are read and written by
//! [`euc_reflect::settings::files`], re-exported here (REFL-09). This module checks the whole
//! project ([`check_project`]) against the module specs, and [`readers`] finds the engine crates
//! that read each setting.

#[cfg(test)]
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use euc_reflect::settings::{Problem, Scope, Tier, Values};

pub use euc_reflect::settings::files::{
    config_dir, game_config_dir, games, load_catalogue, load_values, own_game, save_value,
    LoadedCatalogue, GAMES_DIR, GAME_MANIFEST, PROJECT_CONFIG_DIR, SETTINGS_SUFFIX,
};

use crate::modules::{load_modules, ModuleSpec};

pub mod readers;

use readers::SourceIndex;

/// A live setting and the engine crates that read it (SET-13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRead {
    /// The module whose settings file declares it.
    pub module: String,
    pub key: String,
    /// Every engine crate whose source names the key, in name order.
    pub readers: Vec<String>,
    /// True when none of `readers` is a crate of `module`: the setting is read only by other
    /// modules' crates, as `gameplay.competitive` is by the RHI and terrain ground cover.
    pub outside: bool,
}

/// What [`check`] finds.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Everything wrong; see [`check_project`].
    pub problems: Vec<Problem>,
    /// Every live setting some crate reads, in catalogue order.
    pub reads: Vec<LiveRead>,
}

/// The settings file for `spec`: `docs/game-engine/modules/<group>/<name>.settings.ron`.
pub fn settings_path(spec: &ModuleSpec) -> PathBuf {
    spec.path
        .with_file_name(format!("{}{SETTINGS_SUFFIX}", spec.name))
}

/// Everything wrong with the project's settings: files that do not read, declarations that
/// break the catalogue's checks, a spec heading a setting cites that the spec lacks, a spec
/// with no settings file, a preset whose defaults break a rule, a live setting no engine crate
/// reads, a setting constant ([`readers`]) whose key no settings file declares, saved values
/// that do not fit their declarations, and the new-game questions file
/// ([`crate::new_game::check`]).
pub fn check_project(root: &Path) -> io::Result<Vec<Problem>> {
    check(root).map(|report| report.problems)
}

/// [`check_project`]'s problems, with the crates that read each live setting.
pub fn check(root: &Path) -> io::Result<Report> {
    let loaded = load_catalogue(root)?;
    let sources = SourceIndex::load(root)?;
    let mut reads = Vec::new();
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
            if !setting.live {
                continue;
            }
            let readers = sources.readers(&setting.key);
            if readers.is_empty() {
                problems.push(Problem {
                    module: spec.name.clone(),
                    key: Some(setting.key.clone()),
                    message: "is live, but no source file of any engine crate names it".into(),
                });
                continue;
            }
            reads.push(LiveRead {
                module: spec.name.clone(),
                key: setting.key.clone(),
                outside: !readers
                    .iter()
                    .any(|name| spec.crates.iter().any(|c| c == name)),
                readers: readers.into_iter().map(str::to_owned).collect(),
            });
        }
    }
    for constant in sources.setting_constants() {
        if catalogue.setting(&constant.key).is_some() {
            continue;
        }
        // Only a key under a declared prefix: `/// `notices.json`` is a file name.
        let Some(module) = catalogue.prefix_owner(&constant.key) else {
            continue;
        };
        problems.push(Problem {
            module: module.to_owned(),
            key: Some(constant.key.clone()),
            message: format!(
                "{} names it as a setting in {}, but no settings file declares it",
                constant.crate_name,
                constant.file.display()
            ),
        });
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
        let dir = match (scope, game.as_deref()) {
            (Scope::Game, Some(game)) => game_config_dir(root, game),
            _ => match config_dir(scope, None) {
                Some(dir) => dir,
                None => continue,
            },
        };
        let (values, file_problems) = load_values(&root.join(&dir), catalogue);
        problems.extend(file_problems);
        for mut problem in catalogue.value_problems(&values, scope) {
            problem.message = format!("{} in {}", problem.message, dir.display());
            problems.push(problem);
        }
    }
    Ok(Report { problems, reads })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    /// A one-module project in a temporary folder: `net-demo` owns `euc_net_demo` and declares
    /// three live `Session` settings. Its crate's source names `demo.read` and, as a setting
    /// constant, `demo.missing`, which no settings file declares; `euc_other_demo`, a crate of
    /// no module, names `demo.elsewhere`; nothing names `demo.unread`.
    fn session_project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_{name}_{}", std::process::id()));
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
                "(module: \"net-demo\", prefixes: [\"demo.\"], settings: [{}, {}, {}])",
                setting("demo.read"),
                setting("demo.unread"),
                setting("demo.elsewhere")
            ),
        )
        .unwrap();
        let src = root.join("engine/crates/networking/euc_net_demo/src");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("lib.rs"),
            "pub const READ: &str = \"demo.read\";\n\
             /// `demo.missing` (live): read here, declared nowhere.\n\
             pub const MISSING: &str = \"demo.missing\";\n",
        )
        .unwrap();
        let other = root.join("engine/crates/rendering/euc_other_demo/src/nested");
        fs::create_dir_all(&other).unwrap();
        fs::write(
            other.join("read.rs"),
            "fn on(lookup: impl Fn(&str) -> bool) -> bool { lookup(\"demo.elsewhere\") }\n",
        )
        .unwrap();
        root
    }

    fn messages_about(problems: &[Problem], key: &str) -> Vec<String> {
        problems
            .iter()
            .filter(|p| p.key.as_deref() == Some(key))
            .map(|p| p.message.clone())
            .collect()
    }

    #[test]
    fn a_live_session_setting_needs_a_crate_that_reads_it() {
        // REFL-10: no blanket refusal of live `Session` settings; the usual rule applies.
        let root = session_project("session_check");
        let problems = check_project(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(messages_about(&problems, "demo.read"), Vec::<String>::new());
        let unread = messages_about(&problems, "demo.unread");
        assert_eq!(unread.len(), 1, "{unread:?}");
        assert!(unread[0].contains("no source file"), "{unread:?}");
    }

    #[test]
    fn a_setting_read_only_by_another_modules_crate_is_live_and_its_reader_named() {
        // SET-13: any engine crate counts as a reader, and the report names it.
        let root = session_project("outside_reader");
        let report = check(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            messages_about(&report.problems, "demo.elsewhere"),
            Vec::<String>::new()
        );
        let read = |key: &str| report.reads.iter().find(|r| r.key == key).cloned();
        assert_eq!(
            read("demo.elsewhere"),
            Some(LiveRead {
                module: "net-demo".into(),
                key: "demo.elsewhere".into(),
                readers: vec!["euc_other_demo".into()],
                outside: true,
            })
        );
        let own = read("demo.read").unwrap();
        assert_eq!(
            (own.readers, own.outside),
            (vec!["euc_net_demo".into()], false)
        );
        assert_eq!(read("demo.unread"), None);
    }

    #[test]
    fn a_setting_constant_naming_an_undeclared_key_fails() {
        // SET-13: counting readers anywhere does not let a crate read a key nobody declares.
        let root = session_project("undeclared_reader");
        let problems = check_project(&root).unwrap();
        let _ = fs::remove_dir_all(&root);
        let missing = messages_about(&problems, "demo.missing");
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].contains("euc_net_demo"), "{missing:?}");
        assert!(
            missing[0].contains("no settings file declares it"),
            "{missing:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.module == "net-demo" && p.key.as_deref() == Some("demo.missing")),
            "{problems:?}"
        );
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
    fn gameplay_competitive_is_live_and_read_by_other_modules() {
        // SET-13: the gameplay framework declares it; the RHI and ground cover read it.
        // Built, not written out, so this test does not make euc_knowledge one of its readers.
        let competitive = ["gameplay", "competitive"].join(".");
        let report = check(&engine_root()).unwrap();
        let read = report
            .reads
            .iter()
            .find(|r| r.key == competitive)
            .expect("gameplay.competitive is live and read");
        assert_eq!(read.module, "gameplay-framework");
        assert!(read.outside, "{read:?}");
        for reader in ["euc_rhi", "euc_terrain_render"] {
            assert!(read.readers.iter().any(|r| r == reader), "{read:?}");
        }
    }
}
