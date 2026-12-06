//! The kernel's settings as a game boots with them (KERN-23): its `config/runtime-kernel.ron`,
//! resolved over the kernel's settings file, with a session's values layered last. Every `App` a
//! game, Play or a session host builds takes its [`AppDesc`] from these through
//! [`AppDesc::from_settings`].

use std::io;
use std::path::Path;

use euc_reflect::settings::{Catalogue, ModuleSettings, Resolved, SessionValues, Values};

use crate::AppDesc;

/// The kernel's settings file, built in so a packaged game needs no docs.
pub const KERNEL_SETTINGS: &str =
    include_str!("../../../../../docs/game-engine/modules/core/runtime-kernel.settings.ron");

/// The file a game saves its kernel settings in, inside its `config/` folder.
pub const KERNEL_CONFIG_FILE: &str = "runtime-kernel.ron";

/// The platform's settings file, built in for the two the kernel reads at boot,
/// `plat.crash_handler` and `plat.hang_timeout_s` (PLAT-22).
pub const PLATFORM_SETTINGS: &str =
    include_str!("../../../../../docs/game-engine/modules/core/platform.settings.ron");

/// The file a game saves its platform settings in, inside its `config/` folder.
pub const PLATFORM_CONFIG_FILE: &str = "platform.ron";

/// The platform's settings for a game, from `config/platform.ron` over the platform's rows (a
/// missing folder or file keeps every default). The kernel reads only the crash rows from it.
pub fn platform_settings(config: &Path) -> Result<Resolved, String> {
    let path = config.join(PLATFORM_CONFIG_FILE);
    let saved = match std::fs::read_to_string(&path) {
        Ok(text) => Values::from_ron(&text).map_err(|err| format!("{}: {err}", path.display()))?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Values::new(),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    let module = ModuleSettings::from_ron(PLATFORM_SETTINGS)
        .expect("the platform's settings file reads (a test checks it)");
    Ok(Catalogue::new(vec![module]).resolve(&saved, None))
}

/// The kernel's settings catalogue: [`KERNEL_SETTINGS`] alone.
pub fn kernel_catalogue() -> Catalogue {
    let module = ModuleSettings::from_ron(KERNEL_SETTINGS)
        .expect("the kernel's settings file reads (a test checks it)");
    Catalogue::new(vec![module])
}

/// The kernel's settings for a game: its saved values in `config` (the game's `config/`
/// folder; a missing folder or file keeps every default), resolved over the kernel's rows,
/// then `session`'s values, each checked as a session's are (a live `Session` row of the right
/// kind). A file that does not read, or a session value the kernel refuses, is an error.
///
/// Play passes every `Session` setting of the game, not only the kernel's, so a session key
/// outside the kernel's `kernel.` prefix (`net.lag_ms`) is left to the module that owns it and
/// ignored here (review A-S1). A key inside the prefix that the kernel does not declare is still
/// refused, so a misspelt kernel setting is not lost silently.
pub fn kernel_settings(config: &Path, session: &Values) -> Result<Resolved, String> {
    let path = config.join(KERNEL_CONFIG_FILE);
    let saved = match std::fs::read_to_string(&path) {
        Ok(text) => Values::from_ron(&text).map_err(|err| format!("{}: {err}", path.display()))?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Values::new(),
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    resolve(&saved, session)
}

/// [`kernel_settings`] over values already read.
pub fn resolve(saved: &Values, session: &Values) -> Result<Resolved, String> {
    let catalogue = kernel_catalogue();
    let mut kernel_session = Values::new();
    for (key, value) in session.iter() {
        if catalogue.owner(key).is_some() || catalogue.prefix_owner(key).is_some() {
            kernel_session.set(key.clone(), value.clone());
        }
    }
    let session = SessionValues::from_values(&catalogue, &kernel_session).map_err(|problems| {
        problems
            .iter()
            .map(|problem| {
                format!(
                    "{} {}",
                    problem.key.as_deref().unwrap_or_default(),
                    problem.message
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    let mut resolved = catalogue.resolve(saved, None);
    session.apply(&mut resolved);
    Ok(resolved)
}

impl AppDesc {
    /// A game's app description: [`AppDesc::from_settings`] over [`kernel_settings`] of its
    /// `config/` folder and the session's values (Play's `--pie-setting` flags).
    pub fn from_game_config(config: &Path, session: &Values) -> Result<Self, String> {
        let resolved = kernel_settings(config, session)?;
        let mut desc = Self::from_settings(&resolved).map_err(|err| err.to_string())?;
        desc.read_crash_settings(&platform_settings(config)?)
            .map_err(|err| err.to_string())?;
        Ok(desc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JobMode;
    use euc_reflect::settings::SettingValue;

    fn temp_config(name: &str, text: Option<&str>) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc_kernel_config_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(text) = text {
            std::fs::write(dir.join(KERNEL_CONFIG_FILE), text).unwrap();
        }
        dir
    }

    #[test]
    fn the_built_in_settings_file_reads() {
        let catalogue = kernel_catalogue();
        assert!(catalogue.setting("kernel.tick_rate").is_some());
        assert!(catalogue
            .setting("kernel.deterministic")
            .is_some_and(|s| s.live));
        assert!(catalogue
            .setting("kernel.shuffle_seed")
            .is_some_and(|s| s.live));
    }

    #[test]
    fn a_games_platform_config_sets_the_crash_rows() {
        // PLAT-22: `config/platform.ron` beside the kernel's file.
        let dir = temp_config("crash", None);
        let desc = AppDesc::from_game_config(&dir, &Values::new()).unwrap();
        assert_eq!(desc.crash_handler, crate::CrashHandler::OutOfProcess);
        assert_eq!(desc.hang_timeout_s, 10);
        std::fs::write(
            dir.join(PLATFORM_CONFIG_FILE),
            "{\n    \"plat.crash_handler\": \"off\",\n    \"plat.hang_timeout_s\": 45,\n}\n",
        )
        .unwrap();
        let desc = AppDesc::from_game_config(&dir, &Values::new()).unwrap();
        assert_eq!(desc.crash_handler, crate::CrashHandler::Off);
        assert_eq!(desc.hang_timeout_s, 45);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_config_keeps_the_defaults() {
        let dir = temp_config("missing", None);
        let desc = AppDesc::from_game_config(&dir.join("nowhere"), &Values::new()).unwrap();
        assert_eq!(desc.tick_rate, 120);
        assert_eq!(
            desc.workers, None,
            "kernel.workers 0 is the core count minus 2"
        );
        assert_eq!(desc.job_mode, JobMode::Normal);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_game_config_sets_the_tick_rate() {
        let dir = temp_config("tick", Some("{\n    \"kernel.tick_rate\": 60,\n}\n"));
        let desc = AppDesc::from_game_config(&dir, &Values::new()).unwrap();
        assert_eq!(desc.tick_rate, 60);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn session_values_pick_the_job_mode() {
        let dir = temp_config("session", None);
        let mut session = Values::new();
        session.set("kernel.deterministic", SettingValue::Bool(true));
        let desc = AppDesc::from_game_config(&dir, &session).unwrap();
        assert_eq!(
            desc.job_mode,
            JobMode::Deterministic {
                single_thread: false
            }
        );
        session.set("kernel.shuffle_seed", SettingValue::Int(7));
        let desc = AppDesc::from_game_config(&dir, &session).unwrap();
        assert_eq!(desc.job_mode, JobMode::Shuffle { seed: 7 });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_cannot_set_a_game_row_or_a_bad_value() {
        let mut session = Values::new();
        session.set("kernel.tick_rate", SettingValue::Int(60));
        let err = resolve(&Values::new(), &session).unwrap_err();
        assert!(err.contains("kernel.tick_rate"), "{err}");
        let mut session = Values::new();
        session.set("kernel.deterministic", SettingValue::Int(3));
        assert!(resolve(&Values::new(), &session).is_err());
    }

    #[test]
    fn a_session_key_of_another_module_is_left_to_it() {
        let dir = temp_config("other", Some("{\n    \"kernel.tick_rate\": 60,\n}\n"));
        let mut session = Values::new();
        session.set("net.lag_ms", SettingValue::Int(80));
        session.set("net.name", SettingValue::Text("host".into()));
        let desc = AppDesc::from_game_config(&dir, &session).unwrap();
        let plain = AppDesc::from_game_config(&dir, &Values::new()).unwrap();
        assert_eq!(desc.tick_rate, 60);
        assert_eq!(desc, plain);
        // Beside a kernel value, which still applies.
        session.set("kernel.deterministic", SettingValue::Bool(true));
        let desc = AppDesc::from_game_config(&dir, &session).unwrap();
        assert_eq!(
            desc.job_mode,
            JobMode::Deterministic {
                single_thread: false
            }
        );
        // A key in the kernel's prefix that it does not declare is still refused.
        let mut session = Values::new();
        session.set("kernel.determinstic", SettingValue::Bool(true));
        let err = resolve(&Values::new(), &session).unwrap_err();
        assert!(err.contains("kernel.determinstic"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_config_that_does_not_read_is_an_error() {
        let dir = temp_config("broken", Some("{ \"kernel.tick_rate\": "));
        let err = AppDesc::from_game_config(&dir, &Values::new()).unwrap_err();
        assert!(err.contains(KERNEL_CONFIG_FILE), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
