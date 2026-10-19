//! The collaboration policy, read from the project's settings: which backend, which files need
//! a hard lock, how large an agent's changelist may be, and which commands run before a submit.
//!
//! The settings are declared in `docs/game-engine/modules/editor/collaboration.settings.ron`;
//! a project's values are in `config/collaboration.ron`. The defaults here match the
//! declarations, and a test keeps them in step.

use std::path::Path;

use euc_reflect::settings::{SettingValue, Values};

use crate::paths::{pattern_matches, slash, split_patterns};

/// Which version-control backend the project uses.
pub const VCS_BACKEND: &str = "collab.vcs_backend";
/// Files matching these comma-separated patterns need a hard lock before anyone edits them.
pub const HARD_LOCK_PATTERNS: &str = "collab.hard_lock_patterns";
/// Most files one agent changelist may hold.
pub const AGENT_MAX_CL_FILES: &str = "collab.agent_max_cl_files";
/// Commands run before a submit, separated by `;`.
pub const SUBMIT_CHECKS: &str = "collab.submit_checks";

/// Where a project's collaboration values are saved, relative to its root.
pub const VALUES_FILE: &str = "config/collaboration.ron";

const DEFAULT_PATTERNS: &str = "*.mtex, *.mmesh, terrain/**";
const DEFAULT_MAX_FILES: usize = 2000;

/// The version-control backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Git with LFS for binaries.
    GitLfs,
    /// A Perforce-class depot. Proprietary; waits for a person's licence approval (phase 5).
    Depot,
}

/// What the project's settings say about collaboration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollabPolicy {
    pub backend: Backend,
    /// `.gitattributes`-style patterns, such as `*.mtex`.
    pub hard_lock_patterns: Vec<String>,
    pub agent_max_cl_files: usize,
    /// Each command as its program and arguments. None run through a shell.
    pub submit_checks: Vec<Vec<String>>,
    /// Values that did not read, in plain words.
    pub problems: Vec<String>,
}

impl Default for CollabPolicy {
    fn default() -> Self {
        Self {
            backend: Backend::GitLfs,
            hard_lock_patterns: split_patterns(DEFAULT_PATTERNS),
            agent_max_cl_files: DEFAULT_MAX_FILES,
            submit_checks: Vec::new(),
            problems: Vec::new(),
        }
    }
}

impl CollabPolicy {
    /// From settings, by key. A key `get` does not know keeps its default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut policy = Self::default();
        if let Some(value) = get(VCS_BACKEND) {
            match value.as_str() {
                Some("git_lfs") => policy.backend = Backend::GitLfs,
                Some("depot") => policy.backend = Backend::Depot,
                _ => policy
                    .problems
                    .push(format!("{VCS_BACKEND} is {value}, which is not a backend")),
            }
        }
        if let Some(value) = get(HARD_LOCK_PATTERNS) {
            match value.as_str() {
                Some(text) => policy.hard_lock_patterns = split_patterns(text),
                None => policy
                    .problems
                    .push(format!("{HARD_LOCK_PATTERNS} should be text")),
            }
        }
        if let Some(value) = get(AGENT_MAX_CL_FILES) {
            match value.as_f64() {
                Some(count) if count >= 1.0 => policy.agent_max_cl_files = count as usize,
                _ => policy
                    .problems
                    .push(format!("{AGENT_MAX_CL_FILES} should be a count of files")),
            }
        }
        if let Some(value) = get(SUBMIT_CHECKS) {
            match value.as_str().map(split_commands) {
                Some(Ok(commands)) => policy.submit_checks = commands,
                Some(Err(err)) => policy.problems.push(format!("{SUBMIT_CHECKS}: {err}")),
                None => policy
                    .problems
                    .push(format!("{SUBMIT_CHECKS} should be text")),
            }
        }
        policy
    }

    /// From saved values, such as `config/collaboration.ron`.
    pub fn from_values(values: &Values) -> Self {
        Self::from_settings(|key| values.get(key).cloned())
    }

    /// Reads `config/collaboration.ron` under a project root. No file means the defaults; a
    /// file that does not read keeps the defaults and says so in `problems`.
    pub fn load(project_root: &Path) -> Self {
        match std::fs::read_to_string(project_root.join(VALUES_FILE)) {
            Ok(text) => match Values::from_ron(&text) {
                Ok(values) => Self::from_values(&values),
                Err(err) => Self {
                    problems: vec![format!("{VALUES_FILE} does not read: {err}")],
                    ..Self::default()
                },
            },
            Err(_) => Self::default(),
        }
    }

    /// True when `path` needs a hard lock before anyone edits it.
    pub fn hard_locked(&self, path: &Path) -> bool {
        let path = slash(path);
        self.hard_lock_patterns
            .iter()
            .any(|pattern| pattern_matches(pattern, &path))
    }

    /// The patterns as one line, as the setting spells them.
    pub fn patterns_text(&self) -> String {
        self.hard_lock_patterns.join(", ")
    }
}

/// Commands from the `collab.submit_checks` setting: separated by `;`, each split into words at
/// spaces, with double quotes around a word that holds spaces. Nothing goes through a shell.
pub fn split_commands(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut commands = Vec::new();
    for command in text.split(';') {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        let mut started = false;
        for c in command.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                c if c.is_whitespace() && !quoted => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                c => {
                    word.push(c);
                    started = true;
                }
            }
        }
        if quoted {
            return Err(format!("a quote is not closed in \"{}\"", command.trim()));
        }
        if started {
            words.push(word);
        }
        if !words.is_empty() {
            commands.push(words);
        }
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::settings::ModuleSettings;

    #[test]
    fn defaults_match_the_declared_settings() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../docs/game-engine/modules/editor/collaboration.settings.ron");
        let declared = ModuleSettings::from_ron(&std::fs::read_to_string(file).unwrap()).unwrap();
        let default = |key: &str| {
            declared
                .settings
                .iter()
                .find(|setting| setting.key == key)
                .map(|setting| setting.default.clone())
                .unwrap_or_else(|| panic!("{key} is declared"))
        };
        let policy = CollabPolicy::from_settings(|key| Some(default(key)));
        assert_eq!(policy, CollabPolicy::default());
        assert!(policy.problems.is_empty());
    }

    #[test]
    fn values_change_the_policy() {
        let mut values = Values::new();
        values.set(
            HARD_LOCK_PATTERNS,
            SettingValue::Text("*.png, art/**".into()),
        );
        values.set(AGENT_MAX_CL_FILES, SettingValue::Int(5));
        values.set(
            SUBMIT_CHECKS,
            SettingValue::Text(r#"cargo test -p two_up; tools/check "a b""#.into()),
        );
        let policy = CollabPolicy::from_values(&values);
        assert!(policy.hard_locked(Path::new("x/y.png")));
        assert!(policy.hard_locked(Path::new("art/a.ron")));
        assert!(!policy.hard_locked(Path::new("src/a.ron")));
        assert_eq!(policy.agent_max_cl_files, 5);
        assert_eq!(
            policy.submit_checks,
            [
                vec!["cargo", "test", "-p", "two_up"],
                vec!["tools/check", "a b"]
            ]
        );
        values.set(VCS_BACKEND, SettingValue::Text("svn".into()));
        values.set(SUBMIT_CHECKS, SettingValue::Text("open \"quote".into()));
        let policy = CollabPolicy::from_values(&values);
        assert_eq!(policy.problems.len(), 2);
        assert!(policy.submit_checks.is_empty());
    }

    #[test]
    fn a_project_without_values_gets_the_defaults() {
        let policy = CollabPolicy::load(Path::new("/no/such/project"));
        assert_eq!(policy, CollabPolicy::default());
        assert!(policy.hard_locked(Path::new("terrain/tile_0_0.zst")));
        assert!(policy.hard_locked(Path::new("art/rock.mtex")));
        assert_eq!(policy.patterns_text(), "*.mtex, *.mmesh, terrain/**");
        assert!(split_commands("  ;  ").unwrap().is_empty());
    }
}
