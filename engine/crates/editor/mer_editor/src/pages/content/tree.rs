//! A folder tree over asset paths, for the Content folder list and the World mesh list, and
//! the rules that scope a list to a game.

use std::collections::{HashMap, HashSet};

/// Where every game's own folder starts.
const GAMES: &str = "engine/games/";

/// The game a path belongs to, when it sits in `engine/games/<game>/`.
pub fn game_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(GAMES)?;
    let (game, _) = rest.split_once('/')?;
    (!game.is_empty()).then_some(game)
}

/// True when `path` belongs to `game` or to no game (shared engine and project content).
/// `None` keeps every game.
pub fn in_scope(path: &str, game: Option<&str>) -> bool {
    match (game_of(path), game) {
        (Some(owner), Some(game)) => owner == game,
        _ => true,
    }
}

/// True for world data a person rarely browses as art: files in a world's cells
/// (`world/<world>/cells/...`, see world-partition) and one-file-per-actor files named by a
/// GUID. Content hides them unless "World data" is on.
pub fn is_world_data(path: &str) -> bool {
    let mut segments = path.split('/');
    let in_cells = segments
        .by_ref()
        .position(|segment| segment == "world")
        .is_some()
        && segments.any(|segment| segment == "cells");
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    in_cells || is_guid(stem)
}

/// 16 or more hex digits (an `EntityGuid` or a hash), or a UUID with dashes.
pub fn is_guid(stem: &str) -> bool {
    let digits = stem.chars().filter(|c| *c != '-').count();
    let dashes = stem.len() - digits;
    digits >= 16
        && (dashes == 0 || (dashes == 4 && digits == 32))
        && stem.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
        && stem.chars().any(|c| c.is_ascii_digit())
}

/// The first folder of a path's branch: a game's own folder (`engine/games/<game>`) is one
/// root, so each game and the shared engine content start their own branch.
fn root_of(folder: &str) -> &str {
    if let Some(game) = game_of(&format!("{folder}/")) {
        let end = GAMES.len() + game.len();
        return &folder[..end];
    }
    folder.split('/').next().unwrap_or(folder)
}

/// One folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Relative to the project root. Empty for the hidden top of the tree.
    pub path: String,
    /// The last segment; for a game's root, the game's name.
    pub name: String,
    pub parent: usize,
    /// Sorted by name.
    pub children: Vec<usize>,
    /// Items directly in this folder, as given to [`Tree::build`].
    pub files: Vec<usize>,
    /// Items in this folder and below.
    pub total: usize,
}

impl Node {
    /// True for a game's own folder.
    pub fn is_game(&self) -> bool {
        self.path.starts_with(GAMES)
    }
}

/// Folders as a tree. Node 0 is the hidden top; its children are the roots.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    index: HashMap<String, usize>,
}

/// What a visible row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// Folders `first` to `last`: a chain of folders with no files of their own and one
    /// subfolder each is one row, so deep single paths do not take a row per level.
    Folder {
        depth: usize,
        first: usize,
        last: usize,
    },
    /// An item. `via` is the folder chain it stands for when a folder holds only this item,
    /// so `bldg-039/shell.gltf` is one row.
    File {
        depth: usize,
        item: usize,
        via: Option<(usize, usize)>,
    },
}

impl Tree {
    /// Builds the tree from `(item, path)` pairs; each item sits in its path's folder.
    pub fn build<'a>(items: impl IntoIterator<Item = (usize, &'a str)>) -> Self {
        let mut tree = Tree {
            nodes: vec![Node {
                path: String::new(),
                name: String::new(),
                parent: 0,
                children: Vec::new(),
                files: Vec::new(),
                total: 0,
            }],
            index: HashMap::new(),
        };
        for (item, path) in items {
            let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let node = tree.ensure(folder);
            tree.nodes[node].files.push(item);
        }
        // Parents come before children, so one backwards pass adds up the totals.
        for at in (1..tree.nodes.len()).rev() {
            let node = &tree.nodes[at];
            let (parent, total) = (node.parent, node.total + node.files.len());
            tree.nodes[at].total = total;
            tree.nodes[parent].total += total;
        }
        tree.nodes[0].total += tree.nodes[0].files.len();
        let names: Vec<String> = tree
            .nodes
            .iter()
            .map(|node| node.name.to_lowercase())
            .collect();
        for node in &mut tree.nodes {
            node.children.sort_by(|a, b| names[*a].cmp(&names[*b]));
        }
        // Games first, then the shared engine, then anything else in the project.
        let mut roots = std::mem::take(&mut tree.nodes[0].children);
        roots.sort_by_key(|root| {
            let node = &tree.nodes[*root];
            (!node.is_game(), node.path != "engine", names[*root].clone())
        });
        tree.nodes[0].children = roots;
        tree
    }

    fn ensure(&mut self, folder: &str) -> usize {
        if folder.is_empty() {
            return 0;
        }
        if let Some(node) = self.index.get(folder) {
            return *node;
        }
        let root = root_of(folder);
        let (parent, name) = if root == folder {
            let slashed = format!("{folder}/");
            (0, game_of(&slashed).unwrap_or(folder).to_string())
        } else {
            let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
            (self.ensure(parent), name.to_string())
        };
        let node = self.nodes.len();
        self.nodes.push(Node {
            path: folder.to_string(),
            name,
            parent,
            children: Vec::new(),
            files: Vec::new(),
            total: 0,
        });
        self.nodes[parent].children.push(node);
        self.index.insert(folder.to_string(), node);
        node
    }

    /// The node for a folder path.
    pub fn find(&self, folder: &str) -> Option<usize> {
        self.index.get(folder).copied()
    }

    pub fn roots(&self) -> &[usize] {
        &self.nodes[0].children
    }

    /// Where a chain of single folders starting at `node` ends.
    fn chain_end(&self, node: usize) -> usize {
        let mut last = node;
        loop {
            let at = &self.nodes[last];
            if at.files.is_empty() && at.children.len() == 1 {
                last = at.children[0];
            } else {
                return last;
            }
        }
    }

    /// "content / city" for the chain from `first` to `last`.
    pub fn label(&self, first: usize, last: usize) -> String {
        let mut names = vec![self.nodes[last].name.as_str()];
        let mut at = last;
        while at != first && at != 0 {
            at = self.nodes[at].parent;
            names.push(self.nodes[at].name.as_str());
        }
        names.reverse();
        names.join(" / ")
    }

    /// The rows to draw, with folders open per [`Tree::is_open`]. With `files`, items are
    /// rows too, under their folders.
    pub fn rows(&self, flipped: &HashSet<String>, files: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        for root in self.roots() {
            self.push_rows(*root, 0, flipped, files, &mut rows);
        }
        if files {
            for item in &self.nodes[0].files {
                rows.push(Row::File {
                    depth: 0,
                    item: *item,
                    via: None,
                });
            }
        }
        rows
    }

    fn push_rows(
        &self,
        first: usize,
        depth: usize,
        flipped: &HashSet<String>,
        files: bool,
        rows: &mut Vec<Row>,
    ) {
        // Roots keep their own row so each game is easy to find.
        let last = if depth == 0 {
            first
        } else {
            self.chain_end(first)
        };
        let node = &self.nodes[last];
        if files && depth > 0 && node.children.is_empty() && node.files.len() == 1 {
            rows.push(Row::File {
                depth,
                item: node.files[0],
                via: Some((first, last)),
            });
            return;
        }
        rows.push(Row::Folder { depth, first, last });
        if !self.is_open(last, flipped) {
            return;
        }
        for child in &node.children {
            self.push_rows(*child, depth + 1, flipped, files, rows);
        }
        if files {
            for item in &node.files {
                rows.push(Row::File {
                    depth: depth + 1,
                    item: *item,
                    via: None,
                });
            }
        }
    }

    /// Roots start open and other folders closed; a path in `flipped` is the other way.
    pub fn is_open(&self, node: usize, flipped: &HashSet<String>) -> bool {
        let at = &self.nodes[node];
        (at.parent == 0) != flipped.contains(&at.path)
    }

    /// Opens or closes a folder.
    pub fn toggle(&self, node: usize, flipped: &mut HashSet<String>) {
        let path = &self.nodes[node].path;
        if !flipped.remove(path) {
            flipped.insert(path.clone());
        }
    }

    /// Opens every folder above `folder`, so its row is visible.
    pub fn reveal(&self, folder: &str, flipped: &mut HashSet<String>) {
        let Some(mut at) = self.find(folder) else {
            return;
        };
        while at != 0 {
            at = self.nodes[at].parent;
            if at != 0 && !self.is_open(at, flipped) {
                self.toggle(at, flipped);
            }
        }
    }

    /// The row that shows `folder`, when it is visible.
    pub fn row_of(&self, rows: &[Row], folder: &str) -> Option<usize> {
        let target = self.find(folder)?;
        rows.iter().position(|row| match *row {
            Row::Folder { first, last, .. } => self.chain_contains(first, last, target),
            Row::File { .. } => false,
        })
    }

    fn chain_contains(&self, first: usize, last: usize, target: usize) -> bool {
        let mut at = last;
        loop {
            if at == target {
                return true;
            }
            if at == first || at == 0 {
                return false;
            }
            at = self.nodes[at].parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(paths: &[&str]) -> Tree {
        Tree::build(paths.iter().enumerate().map(|(i, path)| (i, *path)))
    }

    #[test]
    fn games_scope_and_world_data() {
        assert_eq!(game_of("engine/games/two-up/assets/a.png"), Some("two-up"));
        assert_eq!(game_of("engine/content/meshes/box.gltf"), None);
        assert!(in_scope("engine/games/two-up/a.png", Some("two-up")));
        assert!(!in_scope("engine/games/aus-vegas/a.png", Some("two-up")));
        assert!(in_scope("engine/content/box.gltf", Some("two-up")));
        assert!(in_scope("engine/games/aus-vegas/a.png", None));

        assert!(is_world_data(
            "engine/games/sd/world/zone/cells/L0/50_35/terrain/meta.ron"
        ));
        assert!(is_world_data(
            "a/actors/114800d1d526d99492f40d1f55ac23b2.ron"
        ));
        assert!(is_world_data("a/123e4567-e89b-12d3-a456-426614174000.ron"));
        assert!(!is_world_data(
            "engine/games/sd/world/zone/regions/salt.ron"
        ));
        assert!(!is_world_data("art/cells/cell-shading.png"));
        assert!(!is_world_data("art/deadbeefdeadbeefcafe-sky.png"));
        assert!(!is_world_data("audio/whistle_24.wav"));
    }

    #[test]
    fn folders_without_files_keep_their_place() {
        let t = tree(&[
            "engine/games/two-up/assets/sprites/crowd/a.png",
            "engine/games/two-up/assets/sprites/kip/b.png",
            "engine/games/two-up/assets/audio/toss/c.wav",
            "engine/content/meshes/box.gltf",
            "docs/d.png",
        ]);
        let roots: Vec<&str> = t
            .roots()
            .iter()
            .map(|r| t.nodes[*r].name.as_str())
            .collect();
        assert_eq!(
            roots,
            ["two-up", "engine", "docs"],
            "games, engine, the rest"
        );
        let sprites = t.find("engine/games/two-up/assets/sprites").unwrap();
        assert!(
            t.nodes[sprites].files.is_empty(),
            "a folder with no files of its own"
        );
        assert_eq!(t.nodes[sprites].total, 2);
        let crowd = t.find("engine/games/two-up/assets/sprites/crowd").unwrap();
        assert_eq!(
            t.nodes[crowd].parent, sprites,
            "children under their own parent"
        );
        assert_eq!(t.nodes[t.roots()[0]].total, 3);
        assert_eq!(t.nodes[0].total, 5);
    }

    #[test]
    fn rows_open_close_and_merge_single_chains() {
        let t = tree(&[
            "engine/games/av/content/city/a/bldg-1/shell.gltf",
            "engine/games/av/content/city/a/bldg-2/shell.gltf",
            "engine/games/av/content/city/b/props/x.gltf",
            "engine/games/av/content/city/b/props/y.gltf",
        ]);
        let mut flipped = HashSet::new();
        let rows = t.rows(&flipped, false);
        // The root, then content / city merged into one row (closed).
        assert_eq!(rows.len(), 2);
        let Row::Folder { first, last, .. } = rows[1] else {
            panic!("a folder row");
        };
        assert_eq!(t.label(first, last), "content / city");

        t.reveal("engine/games/av/content/city/a/bldg-1", &mut flipped);
        let rows = t.rows(&flipped, true);
        let labels: Vec<String> = rows
            .iter()
            .map(|row| match *row {
                Row::Folder { first, last, .. } => t.label(first, last),
                Row::File { item, via, .. } => {
                    format!(
                        "{item}{}",
                        via.map_or(String::new(), |(f, l)| t.label(f, l))
                    )
                }
            })
            .collect();
        assert_eq!(
            labels,
            [
                "av",
                "content / city",
                "a",
                "0bldg-1",
                "1bldg-2",
                "b / props"
            ]
        );
        assert_eq!(t.row_of(&rows, "engine/games/av/content"), Some(1));
        assert_eq!(
            t.row_of(&rows, "engine/games/av/content/city/b/props"),
            Some(5)
        );

        let root = t.roots()[0];
        t.toggle(root, &mut flipped);
        assert_eq!(
            t.rows(&flipped, true).len(),
            1,
            "a closed root hides the rest"
        );
    }
}
