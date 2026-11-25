//! A game's saved values on the client (SET-11).
//!
//! A game keeps its values for engine settings in `config/<module>.ron`, one file a module,
//! only the values that differ from the default (settings doc §1). The services read their
//! game's file from `--settings` (ONLN-15); the client gets them from the game's own program:
//! [`game_values!`](crate::game_values) builds them in with `include_str!`, so a packaged
//! build carries them inside its executable with no file to lay out or find, and cargo
//! rebuilds the game when the studio or `settings_set` changes one. [`GameValues::read_dir`]
//! reads the same files from a folder at run time, for tools, tests and a game that prefers
//! files.
//!
//! They reach the client through [`crate::PlayerSettingsDesc::with_game_values`]; how they
//! resolve against the player's values is on [`crate::SettingsStore::set_game_values`].

use std::path::Path;

use euc_reflect::settings::Values;

/// A game's saved values for engine settings, from its `config/<module>.ron` files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameValues {
    values: Values,
}

impl GameValues {
    /// No values: every row the game does not save resolves to its catalogue default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Module files as `(path, text)`, as [`game_values!`](crate::game_values) gives them. The
    /// path names the file in an error. A key saved in two files is an error: each setting
    /// belongs to one module, so one of the files is not that module's.
    pub fn from_files(files: &[(&str, &str)]) -> Result<Self, String> {
        let mut out = Values::new();
        let mut owner: Vec<(String, &str)> = Vec::new();
        for (path, text) in files {
            let values = Values::from_ron(text).map_err(|err| format!("{path}: {err}"))?;
            for (key, _) in values.iter() {
                if let Some((_, first)) = owner.iter().find(|(k, _)| k == key) {
                    return Err(format!("{path}: {key} is also saved in {first}"));
                }
                owner.push((key.clone(), path));
            }
            out.extend(values);
        }
        Ok(Self { values: out })
    }

    /// Every `*.ron` file directly in `dir`, in name order. A missing folder is a game that
    /// saves nothing.
    pub fn read_dir(dir: &Path) -> Result<Self, String> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::new()),
            Err(err) => return Err(format!("{}: {err}", dir.display())),
        };
        let mut paths = Vec::new();
        for entry in entries {
            let path = entry
                .map_err(|err| format!("{}: {err}", dir.display()))?
                .path();
            if path.is_file() && path.extension().is_some_and(|e| e == "ron") {
                paths.push(path);
            }
        }
        paths.sort();
        let mut files = Vec::new();
        for path in &paths {
            let text = std::fs::read_to_string(path)
                .map_err(|err| format!("{}: {err}", path.display()))?;
            files.push((path.display().to_string(), text));
        }
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        Self::from_files(&files)
    }

    /// The values, as saved.
    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

impl From<Values> for GameValues {
    fn from(values: Values) -> Self {
        Self { values }
    }
}

/// A game's `config/<module>.ron` files, built into its program, as [`GameValues`]. Paths are
/// relative to the source file that names them, as `include_str!` reads them. Panics when a
/// file is not valid, which a test of the game's catches before it ships:
///
/// ```ignore
/// let values = euc_settings::game_values!("../config/online-services.ron");
/// let desc = PlayerSettingsDesc::rows(&[]).with_game_values(values);
/// ```
#[macro_export]
macro_rules! game_values {
    ($($path:literal),* $(,)?) => {
        $crate::GameValues::from_files(&[$(($path, include_str!($path))),*])
            .expect("a game's saved settings values")
    };
}
