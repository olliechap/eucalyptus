//! What the person (or an agent) has selected, shared by every panel.
//!
//! Panels read the [`Selection`]; changing it goes through the `selection.*` commands, so an
//! agent can select as a person does. A generation counter goes up on every change, so a panel
//! can tell in one comparison whether to rebuild.

use serde::{Deserialize, Serialize};

/// One selected thing. JSON tags each with `kind`: `{"kind": "asset", "path": "props/rock.glb"}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectionItem {
    /// An entity, by its GUID.
    Entity {
        entity: u64,
    },
    /// An asset, by its project path.
    Asset {
        path: String,
    },
    /// A setting, by its key; `game` names the game for game settings.
    Setting {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<String>,
    },
    /// A node in a graph asset.
    GraphNode {
        graph: String,
        node: u64,
    },
    Keyframe {
        track: u64,
        time_ticks: i64,
    },
    /// A terrain cell.
    TerrainRegion {
        x: i32,
        y: i32,
    },
}

impl SelectionItem {
    pub fn asset(path: impl Into<String>) -> Self {
        Self::Asset { path: path.into() }
    }

    pub fn setting(key: impl Into<String>, game: Option<String>) -> Self {
        Self::Setting {
            key: key.into(),
            game,
        }
    }

    /// The kind as JSON names it: `asset`.
    pub fn kind(&self) -> &'static str {
        match self {
            SelectionItem::Entity { .. } => "entity",
            SelectionItem::Asset { .. } => "asset",
            SelectionItem::Setting { .. } => "setting",
            SelectionItem::GraphNode { .. } => "graph_node",
            SelectionItem::Keyframe { .. } => "keyframe",
            SelectionItem::TerrainRegion { .. } => "terrain_region",
        }
    }
}

/// An ordered set of items, with a primary one and a generation counter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    items: Vec<SelectionItem>,
    primary: Option<usize>,
    generation: u64,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[SelectionItem] {
        &self.items
    }

    /// The item the inspector shows first: the last one added, unless one was named.
    pub fn primary(&self) -> Option<&SelectionItem> {
        self.primary.and_then(|at| self.items.get(at))
    }

    pub fn of_kind<'a>(
        &'a self,
        f: impl Fn(&SelectionItem) -> bool + 'a,
    ) -> impl Iterator<Item = &'a SelectionItem> {
        self.items.iter().filter(move |item| f(item))
    }

    /// Goes up by one on every change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn contains(&self, item: &SelectionItem) -> bool {
        self.items.contains(item)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Replaces the selection. Repeats are dropped. Returns false when nothing changed.
    pub(crate) fn set(
        &mut self,
        items: Vec<SelectionItem>,
        primary: Option<SelectionItem>,
    ) -> bool {
        let mut unique: Vec<SelectionItem> = Vec::with_capacity(items.len());
        for item in items {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        let primary_at = match &primary {
            Some(primary) => unique.iter().position(|item| item == primary),
            None => unique.len().checked_sub(1),
        };
        if unique == self.items && primary_at == self.primary {
            return false;
        }
        self.items = unique;
        self.primary = primary_at;
        self.generation += 1;
        true
    }

    /// Adds items after the current ones; the last becomes primary.
    pub(crate) fn add(&mut self, items: Vec<SelectionItem>) -> bool {
        let mut all = self.items.clone();
        all.extend(items);
        let primary = all.last().cloned();
        self.set(all, primary)
    }

    /// Adds the item, or removes it when it is already selected.
    pub(crate) fn toggle(&mut self, item: SelectionItem) -> bool {
        if self.contains(&item) {
            let primary = self.primary().filter(|p| **p != item).cloned();
            let rest: Vec<SelectionItem> =
                self.items.iter().filter(|i| **i != item).cloned().collect();
            let primary = primary.or_else(|| rest.last().cloned());
            self.set(rest, primary)
        } else {
            self.add(vec![item])
        }
    }

    pub(crate) fn clear(&mut self) -> bool {
        self.set(Vec::new(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_bump_the_generation_and_repeats_do_not() {
        let mut selection = Selection::new();
        let rock = SelectionItem::asset("props/rock.glb");
        let fps = SelectionItem::setting("editor.max_fps", None);
        assert!(selection.set(vec![rock.clone(), rock.clone()], None));
        assert_eq!(selection.len(), 1);
        assert_eq!(selection.generation(), 1);
        assert!(
            !selection.set(vec![rock.clone()], None),
            "the same selection"
        );
        assert_eq!(selection.generation(), 1);
        assert!(selection.add(vec![fps.clone()]));
        assert_eq!(selection.primary(), Some(&fps));
        assert!(selection.toggle(fps.clone()));
        assert_eq!(selection.items(), std::slice::from_ref(&rock));
        assert_eq!(selection.primary(), Some(&rock));
        assert_eq!(selection.of_kind(|i| i.kind() == "asset").count(), 1);
        assert!(selection.clear());
        assert!(selection.primary().is_none());
        assert_eq!(selection.generation(), 4);
    }

    #[test]
    fn items_read_as_tagged_json() {
        let item = SelectionItem::asset("props/rock.glb");
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "asset", "path": "props/rock.glb"})
        );
        assert_eq!(serde_json::from_value::<SelectionItem>(json).unwrap(), item);
    }
}
