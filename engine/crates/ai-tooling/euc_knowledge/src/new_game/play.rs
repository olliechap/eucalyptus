//! How the studio's Play runs a game beyond its Play flags: the `play` block of `game.ron`.
//!
//! A game that needs more than the flags says so here, for everyone on the project: arguments
//! and environment variables Play always passes, the ways to play it takes, and the values each
//! person gives for their own machine, such as a data pack kept outside the repository. Those
//! values are not in `game.ron`; the studio keeps them per machine and passes them as an
//! argument or an environment variable the game names.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The `play` block of `game.ron`. Every field may be left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlaySpec {
    /// Arguments after Play's own flags, the same for everyone. `{project}` and `{game}` stand
    /// for the project folder and the game's folder.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Environment variables for the game, the same for everyone, with the same placeholders.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The ways to play the game takes: `standalone`, `simulate_only`. Empty takes every way.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<String>,
    /// Why a way to play is left out, shown on it in the studio.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub modes_note: String,
    /// Values each person gives for their own machine.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<PlayInput>,
}

impl PlaySpec {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The input with this id.
    pub fn input(&self, id: &str) -> Option<&PlayInput> {
        self.inputs.iter().find(|input| input.id == id)
    }

    /// Everything wrong with the block: inputs without an id, a label or a way to reach the
    /// game, ids used twice, and ways to play the studio does not know.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for mode in &self.modes {
            if !MODES.contains(&mode.as_str()) {
                problems.push(format!(
                    "play.modes names \"{mode}\"; the ways to play are {}",
                    MODES.join(", ")
                ));
            }
        }
        for (index, input) in self.inputs.iter().enumerate() {
            if input.id.trim().is_empty() || input.label.trim().is_empty() {
                problems.push(format!("play.inputs[{index}] needs an id and a label"));
            }
            if input.arg.is_none() && input.env.is_none() {
                problems.push(format!(
                    "play.inputs \"{}\" names neither an arg nor an env, so the game never gets it",
                    input.id
                ));
            }
            if self.inputs[..index]
                .iter()
                .any(|other| other.id == input.id)
            {
                problems.push(format!("play.inputs \"{}\" is listed twice", input.id));
            }
        }
        problems
    }
}

/// The ways to play `play.modes` may name, as `editor.pie.default_mode` stores them.
pub const MODES: [&str; 2] = ["standalone", "simulate_only"];

/// What kind of value an input takes, so the studio can check it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayInputKind {
    #[default]
    Text,
    /// A folder; a relative one is taken from the project folder.
    Folder,
    /// A file; a relative one is taken from the project folder.
    File,
}

/// A value each person gives for their own machine.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlayInput {
    /// The key the studio keeps the value under: `data`.
    pub id: String,
    /// What people call it: `Data pack`.
    pub label: String,
    /// A sentence or two on what it is and where it comes from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub help: String,
    pub kind: PlayInputKind,
    /// Passed as this argument followed by the value: `--data`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
    /// Set as this environment variable: `POKERED_DATA`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// Play starts without it, because the game finds the value on its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// For a folder, a file it must hold, such as `pack.ron`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
}

impl PlayInput {
    /// Why `value` will not do, or `None` when it will. `value` is already resolved: a folder
    /// or file is absolute. An empty value is wrong only when the input is not optional.
    pub fn check(&self, value: &str) -> Option<String> {
        let value = value.trim();
        if value.is_empty() {
            return (!self.optional).then(|| format!("{} is not set.", self.label));
        }
        let path = Path::new(value);
        match self.kind {
            PlayInputKind::Text => None,
            PlayInputKind::Folder if !path.is_dir() => {
                Some(format!("{}: there is no folder at {value}.", self.label))
            }
            PlayInputKind::Folder => self
                .expect
                .as_deref()
                .filter(|file| !path.join(file).is_file())
                .map(|file| format!("{}: {value} has no {file}.", self.label)),
            PlayInputKind::File if !path.is_file() => {
                Some(format!("{}: there is no file at {value}.", self.label))
            }
            PlayInputKind::File => None,
        }
    }
}

/// `text` with `{project}` and `{game}` replaced by those folders, written with `/`.
pub fn expand(text: &str, project: &Path, game: &Path) -> String {
    let slash = |path: &Path| path.to_string_lossy().replace('\\', "/");
    text.replace("{project}", &slash(project))
        .replace("{game}", &slash(game))
}

/// Splits a line of arguments as a shell would, without expanding anything: words split on
/// spaces, and double or single quotes keep spaces in a word. A quote left open runs to the end.
pub fn split_args(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_play_block_reads_with_every_field_optional() {
        let spec: PlaySpec = euc_reflect::from_ron(
            r#"(
                modes: ["standalone"],
                inputs: [(id: "data", label: "Data pack", kind: folder, arg: Some("--data"), optional: true, expect: Some("pack.ron"))],
            )"#,
        )
        .unwrap();
        assert_eq!(spec.modes, ["standalone"]);
        assert_eq!(spec.input("data").unwrap().kind, PlayInputKind::Folder);
        assert!(spec.problems().is_empty());
        assert!(PlaySpec::default().is_empty());
        let bad = PlaySpec {
            modes: vec!["listen".into()],
            inputs: vec![PlayInput {
                id: "x".into(),
                label: "X".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(bad.problems().len(), 2);
    }

    #[test]
    fn inputs_check_their_values() {
        let dir = std::env::temp_dir().join(format!("euc-play-input-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut input = PlayInput {
            id: "data".into(),
            label: "Data pack".into(),
            kind: PlayInputKind::Folder,
            arg: Some("--data".into()),
            expect: Some("pack.ron".into()),
            ..Default::default()
        };
        assert_eq!(input.check("").as_deref(), Some("Data pack is not set."));
        input.optional = true;
        assert_eq!(input.check("  "), None);
        let shown = dir.to_string_lossy().to_string();
        assert!(input.check(&shown).unwrap().contains("has no pack.ron"));
        std::fs::write(dir.join("pack.ron"), "()").unwrap();
        assert_eq!(input.check(&shown), None);
        assert!(input
            .check(&dir.join("nope").to_string_lossy())
            .unwrap()
            .contains("no folder"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arguments_split_like_a_shell_and_placeholders_expand() {
        assert_eq!(
            split_args(r#"--size 640x576  --data "C:\My Games\pack" --name 'a b' """#),
            [
                "--size",
                "640x576",
                "--data",
                r"C:\My Games\pack",
                "--name",
                "a b",
                ""
            ]
        );
        assert!(split_args("   ").is_empty());
        assert_eq!(
            expand(
                "{project}/../pack:{game}",
                Path::new(r"C:\p"),
                Path::new("/g")
            ),
            "C:/p/../pack:/g"
        );
    }
}
