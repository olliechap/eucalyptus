//! Keyboard shortcuts: chords bound to command ids.
//!
//! A chord is written `Ctrl+Shift+Z`: modifiers `Ctrl`, `Shift`, `Alt` in that order, then the
//! key. On macOS the studio reads `Cmd` as `Ctrl`. The `editor.keymap` setting picks the preset;
//! `default` is the only one so far (the Unreal-, Unity- and Blender-like presets are phase 5).

use serde::{Deserialize, Serialize};

/// One shortcut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBinding {
    pub chord: String,
    pub command: String,
    /// Where it applies, such as `viewport`; `None` is everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

/// A set of shortcuts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keymap {
    pub name: String,
    pub bindings: Vec<KeyBinding>,
}

/// The presets the `editor.keymap` setting offers that exist today.
pub const PRESETS: [&str; 1] = ["default"];

impl Keymap {
    /// A preset by its `editor.keymap` value. Only `default` exists so far.
    pub fn preset(name: &str) -> Option<Keymap> {
        match name {
            "default" => Some(Self::default_preset()),
            _ => None,
        }
    }

    fn default_preset() -> Keymap {
        let bind = |chord: &str, command: &str| KeyBinding {
            chord: chord.into(),
            command: command.into(),
            context: None,
        };
        Keymap {
            name: "default".into(),
            bindings: vec![
                bind("Ctrl+Z", "edit.undo"),
                bind("Ctrl+Shift+Z", "edit.redo"),
                bind("Ctrl+Y", "edit.redo"),
                // Play: Alt P as in Unreal; stop and step as in a debugger.
                bind("Alt+P", "pie.start"),
                bind("Shift+F5", "pie.stop"),
                bind("F10", "pie.step"),
            ],
        }
    }

    /// The command a chord runs in `context`. A binding for the context wins over a global one.
    pub fn command_for(&self, chord: &str, context: Option<&str>) -> Option<&str> {
        let chord = normalize(chord)?;
        let matches = |binding: &&KeyBinding| normalize(&binding.chord).as_deref() == Some(&chord);
        let scoped = context.and_then(|context| {
            self.bindings
                .iter()
                .filter(matches)
                .find(|binding| binding.context.as_deref() == Some(context))
        });
        scoped
            .or_else(|| {
                self.bindings
                    .iter()
                    .filter(matches)
                    .find(|binding| binding.context.is_none())
            })
            .map(|binding| binding.command.as_str())
    }

    /// Every chord bound to `command`, for menus and the palette.
    pub fn chords_for(&self, command: &str) -> Vec<String> {
        self.bindings
            .iter()
            .filter(|binding| binding.command == command)
            .filter_map(|binding| normalize(&binding.chord))
            .collect()
    }

    /// Chords bound twice in the same context to different commands.
    pub fn conflicts(&self) -> Vec<(String, Vec<String>)> {
        let mut seen: Vec<(String, Option<String>, Vec<String>)> = Vec::new();
        for binding in &self.bindings {
            let Some(chord) = normalize(&binding.chord) else {
                continue;
            };
            match seen
                .iter_mut()
                .find(|(c, context, _)| *c == chord && *context == binding.context)
            {
                Some((_, _, commands)) => {
                    if !commands.contains(&binding.command) {
                        commands.push(binding.command.clone());
                    }
                }
                None => seen.push((
                    chord,
                    binding.context.clone(),
                    vec![binding.command.clone()],
                )),
            }
        }
        seen.into_iter()
            .filter(|(_, _, commands)| commands.len() > 1)
            .map(|(chord, _, commands)| (chord, commands))
            .collect()
    }
}

/// A chord in its one written form, `Ctrl+Shift+Z`, or `None` when it has no key or an
/// unknown modifier.
pub fn normalize(chord: &str) -> Option<String> {
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    let mut key: Option<String> = None;
    for part in chord.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => alt = true,
            _ if key.is_none() => {
                let mut chars = part.chars();
                key = Some(match (chars.next(), chars.next()) {
                    (Some(c), None) => c.to_ascii_uppercase().to_string(),
                    _ => {
                        let mut name = part.to_ascii_lowercase();
                        if let Some(first) = name.get_mut(0..1) {
                            first.make_ascii_uppercase();
                        }
                        name
                    }
                });
            }
            _ => return None,
        }
    }
    let key = key?;
    let mut out = String::new();
    for (on, name) in [(ctrl, "Ctrl+"), (shift, "Shift+"), (alt, "Alt+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_preset_binds_undo_and_redo_without_conflicts() {
        let keymap = Keymap::preset("default").unwrap();
        assert_eq!(keymap.command_for("ctrl+z", None), Some("edit.undo"));
        assert_eq!(keymap.command_for("Shift+Ctrl+Z", None), Some("edit.redo"));
        assert_eq!(
            keymap.command_for("Cmd+Y", Some("viewport")),
            Some("edit.redo")
        );
        assert_eq!(keymap.command_for("Ctrl+X", None), None);
        assert_eq!(keymap.chords_for("edit.redo"), ["Ctrl+Shift+Z", "Ctrl+Y"]);
        assert!(keymap.conflicts().is_empty());
        assert!(Keymap::preset("unreal").is_none(), "phase 5");
    }

    #[test]
    fn scoped_bindings_win_and_conflicts_are_found() {
        let mut keymap = Keymap::preset("default").unwrap();
        keymap.bindings.push(KeyBinding {
            chord: "Ctrl+Z".into(),
            command: "terrain.undo_stroke".into(),
            context: Some("terrain".into()),
        });
        assert_eq!(
            keymap.command_for("Ctrl+Z", Some("terrain")),
            Some("terrain.undo_stroke")
        );
        assert_eq!(
            keymap.command_for("Ctrl+Z", Some("viewport")),
            Some("edit.undo")
        );
        assert!(keymap.conflicts().is_empty(), "different contexts");
        keymap.bindings.push(KeyBinding {
            chord: "ctrl+y".into(),
            command: "entity.duplicate".into(),
            context: None,
        });
        assert_eq!(
            keymap.conflicts(),
            vec![(
                "Ctrl+Y".to_string(),
                vec!["edit.redo".to_string(), "entity.duplicate".to_string()]
            )]
        );
        assert_eq!(normalize("Ctrl+Hyper+Z"), None);
        assert_eq!(normalize("Ctrl+"), None);
        assert_eq!(normalize("alt+f4").as_deref(), Some("Alt+F4"));
    }
}
