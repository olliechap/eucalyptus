//! Launcher, inspector, cvar list, and play-in-editor state.
//! These are the shell's data. The window layout stays in `ui`.

use std::path::PathBuf;

use mer_ecs::Entity;

/// One openable project. Wiki and changes come from these paths, not from the editor binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub wiki_root: PathBuf,
    pub changes_path: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launcher {
    pub projects: Vec<Project>,
    pub selected: Option<usize>,
}

impl Launcher {
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.projects.len() {
            return false;
        }
        self.selected = Some(index);
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inspector {
    pub entity_bits: Option<u64>,
    pub components: Vec<String>,
}

impl Inspector {
    /// Empty when nothing is selected. A selected entity is shown by index.
    pub fn selection_label(&self) -> String {
        match self.entity_bits.and_then(Entity::from_bits) {
            Some(entity) => format!("Entity {}", entity.index()),
            None => "Nothing selected".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CvarPanel {
    pub rows: Vec<(String, String)>,
}

impl CvarPanel {
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let name = name.into();
        if let Some(row) = self.rows.iter_mut().find(|(existing, _)| existing == &name) {
            row.1 = value.into();
        } else {
            self.rows.push((name, value.into()));
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PieSession {
    pub running: bool,
    pub ticks: u64,
}

impl PieSession {
    pub fn start(&mut self) {
        self.running = true;
    }

    pub fn stop(&mut self) {
        self.running = false;
    }

    pub fn step(&mut self, ticks: u64) {
        if self.running {
            self.ticks = self.ticks.saturating_add(ticks);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentBrowser {
    pub paths: Vec<String>,
    pub template: String,
}

#[derive(Clone, Debug, Default)]
pub struct UndoStack {
    actions: Vec<String>,
    cursor: usize,
}

impl UndoStack {
    pub fn push(&mut self, action: impl Into<String>) {
        self.actions.truncate(self.cursor);
        self.actions.push(action.into());
        self.cursor = self.actions.len();
    }

    pub fn undo(&mut self) -> Option<String> {
        if self.cursor == 0 {
            return None;
        }
        self.cursor -= 1;
        Some(self.actions[self.cursor].clone())
    }

    pub fn redo(&mut self) -> Option<String> {
        if self.cursor >= self.actions.len() {
            return None;
        }
        let action = self.actions[self.cursor].clone();
        self.cursor += 1;
        Some(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_inspector_cvars_pie_and_undo() {
        let mut launcher = Launcher {
            projects: vec![Project {
                name: "studio".into(),
                wiki_root: PathBuf::new(),
                changes_path: PathBuf::new(),
            }],
            selected: None,
        };
        assert!(launcher.select(0));
        assert!(!launcher.select(3));
        let inspector = Inspector::default();
        assert_eq!(inspector.selection_label(), "Nothing selected");
        assert!(inspector.components.is_empty());
        let selected = Inspector {
            entity_bits: Some(((1u64) << 32) | 7),
            components: vec!["Transform".into()],
        };
        assert_eq!(selected.selection_label(), "Entity 7");
        assert_eq!(selected.components, vec!["Transform".to_string()]);
        let mut cvars = CvarPanel::default();
        cvars.set("audio.volume", "0.5");
        cvars.set("audio.volume", "0.2");
        assert_eq!(cvars.rows, vec![("audio.volume".into(), "0.2".into())]);
        let mut pie = PieSession::default();
        pie.step(2);
        assert_eq!(pie.ticks, 0);
        pie.start();
        pie.step(3);
        pie.stop();
        assert_eq!(pie.ticks, 3);
        let mut undo = UndoStack::default();
        undo.push("move");
        undo.push("scale");
        assert_eq!(undo.undo().as_deref(), Some("scale"));
        assert_eq!(undo.redo().as_deref(), Some("scale"));
    }
}
