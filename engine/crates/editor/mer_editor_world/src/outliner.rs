//! The outliner: a level's actors as a tree of folders and children, filtered by a search line
//! and flattened into rows a panel draws a screenful at a time.
//!
//! Search terms: free words match the name, type or folder; `type:Light` matches the outliner
//! type or any component name; `tag:prop` a tag; `name:"Box A"` the name; `cell:0_0` the cell.
//! Several values for one key are alternatives; different keys and free words must all match.
//! Matching is case-insensitive. While a search is on, matches show with their parents and
//! folders, opened.
//!
//! A parent with more children than the bucket size groups them into closed buckets by name, so
//! opening it never builds every row at once.

use std::collections::{BTreeMap, BTreeSet};

use crate::actor::{guid_text, Actor};
use crate::document::WorldDocument;

/// A parsed search line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutlinerFilter {
    /// Free words, lower case.
    pub text: Vec<String>,
    pub types: Vec<String>,
    pub tags: Vec<String>,
    pub names: Vec<String>,
    pub cells: Vec<String>,
}

impl OutlinerFilter {
    /// Reads a search line. Double quotes keep spaces in a value; an unknown `key:` is a word.
    pub fn parse(line: &str) -> OutlinerFilter {
        let mut filter = OutlinerFilter::default();
        for token in tokens(line) {
            let lower = token.to_lowercase();
            let (key, value) = match lower.split_once(':') {
                Some((key, value)) if !value.is_empty() => (key.to_string(), value.to_string()),
                _ => (String::new(), lower.clone()),
            };
            match key.as_str() {
                "type" => filter.types.push(value),
                "tag" => filter.tags.push(value),
                "name" => filter.names.push(value),
                "cell" => filter.cells.push(value),
                _ => filter.text.push(lower),
            }
        }
        filter
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.types.is_empty()
            && self.tags.is_empty()
            && self.names.is_empty()
            && self.cells.is_empty()
    }

    /// Whether `actor` (in cell `cell`) matches.
    pub fn matches(&self, actor: &Actor, cell: &str) -> bool {
        let name = actor.name.to_lowercase();
        let type_name = actor.type_name().to_lowercase();
        let folder = actor.folder.to_lowercase();
        let words = self.text.iter().all(|word| {
            name.contains(word.as_str())
                || type_name.contains(word.as_str())
                || folder.contains(word.as_str())
        });
        let types = self.types.is_empty()
            || self.types.iter().any(|t| {
                *t == type_name || actor.components.keys().any(|c| c.to_lowercase() == *t)
            });
        let tags = self.tags.is_empty() || {
            let have: Vec<String> = actor.tags().iter().map(|t| t.to_lowercase()).collect();
            self.tags.iter().any(|t| have.contains(t))
        };
        let names = self.names.is_empty() || self.names.iter().any(|n| name.contains(n.as_str()));
        let cells = self.cells.is_empty() || self.cells.iter().any(|c| c == cell);
        words && types && tags && names && cells
    }
}

fn tokens(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// What a row stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Folder,
    Actor(u64),
    /// A group of a crowded parent's children.
    Bucket,
}

/// One outliner row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlinerRow {
    /// Stable across rebuilds: what opening and closing remember.
    pub key: String,
    pub depth: usize,
    pub kind: RowKind,
    pub label: String,
    /// The actor's outliner type, or "Folder" / "Group".
    pub type_name: &'static str,
    /// Open or closed when it has rows under it.
    pub open: Option<bool>,
    /// Rows under it, counted through closed ones.
    pub count: usize,
    /// It matched the search (parents shown for context did not).
    pub matched: bool,
    /// A part of a prefab instance.
    pub part: bool,
}

/// The outliner over one level.
#[derive(Clone, Debug)]
pub struct Outliner {
    filter: OutlinerFilter,
    /// Rows opened or closed against their default.
    flipped: BTreeSet<String>,
    bucket: usize,
    built: Option<u64>,
    rows: Vec<OutlinerRow>,
    matches: usize,
}

impl Default for Outliner {
    fn default() -> Self {
        Self::new(1000)
    }
}

/// The key of an actor's row.
pub fn actor_key(guid: u64) -> String {
    format!("a:{}", guid_text(guid))
}

impl Outliner {
    pub fn new(bucket: usize) -> Self {
        Self {
            filter: OutlinerFilter::default(),
            flipped: BTreeSet::new(),
            bucket: bucket.max(2),
            built: None,
            rows: Vec::new(),
            matches: 0,
        }
    }

    pub fn set_filter(&mut self, filter: OutlinerFilter) {
        if filter != self.filter {
            self.filter = filter;
            self.built = None;
        }
    }

    pub fn filter(&self) -> &OutlinerFilter {
        &self.filter
    }

    pub fn set_bucket_size(&mut self, size: usize) {
        if size.max(2) != self.bucket {
            self.bucket = size.max(2);
            self.built = None;
        }
    }

    /// Opens or closes the row with `key`.
    pub fn toggle(&mut self, key: &str) {
        if !self.flipped.remove(key) {
            self.flipped.insert(key.to_string());
        }
        self.built = None;
    }

    /// Rebuilds the rows when the level, filter or open rows changed.
    pub fn update(&mut self, doc: &WorldDocument) {
        if self.built == Some(doc.generation()) {
            return;
        }
        self.rows.clear();
        self.matches = 0;
        let mut kids: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut tops: Vec<u64> = Vec::new();
        for actor in doc.actors() {
            match actor.parent.filter(|p| doc.actor(*p).is_some()) {
                Some(parent) => kids.entry(parent).or_default().push(actor.guid),
                None => tops.push(actor.guid),
            }
        }
        // While searching: what matched and every parent above it.
        let shown: Option<BTreeSet<u64>> = (!self.filter.is_empty()).then(|| {
            let mut shown = BTreeSet::new();
            for actor in doc.actors() {
                let cell = doc.cell_of(actor.guid).folder();
                if self.filter.matches(actor, &cell) {
                    self.matches += 1;
                    let mut at = Some(actor.guid);
                    while let Some(guid) = at {
                        if !shown.insert(guid) {
                            break;
                        }
                        at = doc.actor(guid).and_then(|a| a.parent);
                    }
                }
            }
            shown
        });
        let build = Build {
            doc,
            kids: &kids,
            shown: shown.as_ref(),
            filter: &self.filter,
            flipped: &self.flipped,
            bucket: self.bucket,
        };
        // Top-level actors by folder; folders nest on `/`.
        let mut folders = Folder::default();
        for guid in tops {
            if shown.as_ref().is_some_and(|s| !s.contains(&guid)) {
                continue;
            }
            let folder = doc
                .actor(guid)
                .map(|a| a.folder.clone())
                .unwrap_or_default();
            let mut node = &mut folders;
            for part in folder.split('/').filter(|p| !p.is_empty()) {
                node = node.folders.entry(part.to_string()).or_default();
            }
            node.actors.push(guid);
        }
        build.folder(&folders, "", 0, &mut self.rows);
        self.built = Some(doc.generation());
    }

    pub fn total_rows(&self) -> usize {
        self.rows.len()
    }

    /// Actors that matched the search; 0 without one.
    pub fn matches(&self) -> usize {
        self.matches
    }

    /// The rows in `range` (clamped).
    pub fn visible_rows(&self, range: std::ops::Range<usize>) -> &[OutlinerRow] {
        let end = range.end.min(self.rows.len());
        &self.rows[range.start.min(end)..end]
    }

    /// Opens the folders, parents and buckets above `guid`; its row index after the next update.
    pub fn reveal(&mut self, doc: &WorldDocument, guid: u64) -> Option<usize> {
        let mut changed = false;
        let mut at = doc.actor(guid).and_then(|a| a.parent);
        let mut top = guid;
        while let Some(parent) = at {
            let key = actor_key(parent);
            if self.is_closed(&key, doc, parent) {
                self.toggle(&key);
                changed = true;
            }
            top = parent;
            at = doc.actor(parent).and_then(|a| a.parent);
        }
        if let Some(actor) = doc.actor(top) {
            let mut path = String::new();
            for part in actor.folder.split('/').filter(|p| !p.is_empty()) {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(part);
                let key = format!("f:{path}");
                if self.flipped.contains(&key) {
                    self.toggle(&key);
                    changed = true;
                }
            }
        }
        if changed {
            self.built = None;
        }
        self.update(doc);
        // Buckets above it, if any.
        let mut index = self.index_of(guid);
        let mut guard = 0;
        while index.is_none() && guard < 8 {
            guard += 1;
            let bucket = self
                .rows
                .iter()
                .find(|r| {
                    r.kind == RowKind::Bucket
                        && r.open == Some(false)
                        && self.bucket_holds(r, doc, guid)
                })
                .map(|r| r.key.clone());
            let Some(key) = bucket else {
                break;
            };
            self.toggle(&key);
            self.update(doc);
            index = self.index_of(guid);
        }
        index
    }

    fn bucket_holds(&self, row: &OutlinerRow, doc: &WorldDocument, guid: u64) -> bool {
        // Bucket keys name their parent, then the first and last GUID they hold in name order.
        let Some(actor) = doc.actor(guid) else {
            return false;
        };
        let parent = match actor.parent.filter(|p| doc.actor(*p).is_some()) {
            Some(parent) => actor_key(parent),
            None => format!(
                "f:{}",
                actor
                    .folder
                    .split('/')
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("/")
            ),
        };
        let Some(range) = row.key.strip_prefix(&format!("b:{parent}#")) else {
            return false;
        };
        let Some((first, last)) = range.split_once('~') else {
            return false;
        };
        let order = |g: &str| {
            crate::actor::parse_guid(g)
                .and_then(|g| doc.actor(g))
                .map(|a| (a.name.to_lowercase(), a.guid))
        };
        let (Some(lo), Some(hi)) = (order(first), order(last)) else {
            return false;
        };
        let me = (actor.name.to_lowercase(), actor.guid);
        lo <= me && me <= hi
    }

    fn is_closed(&self, key: &str, doc: &WorldDocument, guid: u64) -> bool {
        let default = doc.actor(guid).is_some_and(|a| a.prefab.is_none());
        default == self.flipped.contains(key)
    }

    /// The row of `guid`, if it is showing.
    pub fn index_of(&self, guid: u64) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| r.kind == RowKind::Actor(guid))
    }

    /// The actors shown between two rows, inclusive, for shift-click.
    pub fn actors_between(&self, a: usize, b: usize) -> Vec<u64> {
        let (lo, hi) = (a.min(b), a.max(b));
        self.visible_rows(lo..hi + 1)
            .iter()
            .filter_map(|r| match r.kind {
                RowKind::Actor(guid) => Some(guid),
                _ => None,
            })
            .collect()
    }
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    actors: Vec<u64>,
}

impl Folder {
    fn count(&self) -> usize {
        self.actors.len() + self.folders.values().map(Folder::count).sum::<usize>()
    }
}

struct Build<'a> {
    doc: &'a WorldDocument,
    kids: &'a BTreeMap<u64, Vec<u64>>,
    shown: Option<&'a BTreeSet<u64>>,
    filter: &'a OutlinerFilter,
    flipped: &'a BTreeSet<String>,
    bucket: usize,
}

impl Build<'_> {
    fn open(&self, key: &str, default: bool) -> bool {
        if self.shown.is_some() && !key.starts_with("b:") {
            return true;
        }
        default != self.flipped.contains(key)
    }

    fn folder(&self, folder: &Folder, path: &str, depth: usize, rows: &mut Vec<OutlinerRow>) {
        for (name, sub) in &folder.folders {
            let full = if path.is_empty() {
                name.clone()
            } else {
                format!("{path}/{name}")
            };
            let key = format!("f:{full}");
            let open = self.open(&key, true);
            rows.push(OutlinerRow {
                key,
                depth,
                kind: RowKind::Folder,
                label: name.clone(),
                type_name: "Folder",
                open: Some(open),
                count: sub.count(),
                matched: false,
                part: false,
            });
            if open {
                self.folder(sub, &full, depth + 1, rows);
            }
        }
        self.list(&folder.actors, &format!("f:{path}"), depth, rows);
    }

    fn list(&self, guids: &[u64], parent: &str, depth: usize, rows: &mut Vec<OutlinerRow>) {
        let mut sorted: Vec<&Actor> = guids
            .iter()
            .filter(|g| self.shown.is_none_or(|s| s.contains(g)))
            .filter_map(|g| self.doc.actor(*g))
            .collect();
        sorted.sort_by_cached_key(|a| (a.name.to_lowercase(), a.guid));
        if sorted.len() <= self.bucket {
            for actor in sorted {
                self.actor(actor, depth, rows);
            }
            return;
        }
        for chunk in sorted.chunks(self.bucket) {
            let (first, last) = (chunk[0], chunk[chunk.len() - 1]);
            let key = format!(
                "b:{parent}#{}~{}",
                guid_text(first.guid),
                guid_text(last.guid)
            );
            let open = self.open(&key, false);
            rows.push(OutlinerRow {
                key,
                depth,
                kind: RowKind::Bucket,
                label: format!("{} … {}", short(&first.name), short(&last.name)),
                type_name: "Group",
                open: Some(open),
                count: chunk.len(),
                matched: false,
                part: false,
            });
            if open {
                for actor in chunk {
                    self.actor(actor, depth + 1, rows);
                }
            }
        }
    }

    fn actor(&self, actor: &Actor, depth: usize, rows: &mut Vec<OutlinerRow>) {
        let key = actor_key(actor.guid);
        let children = self.kids.get(&actor.guid).map_or(&[][..], Vec::as_slice);
        let visible = children
            .iter()
            .filter(|g| self.shown.is_none_or(|s| s.contains(g)))
            .count();
        // Prefab instances start closed: their parts come from the prefab.
        let open = (visible > 0).then(|| self.open(&key, actor.prefab.is_none()));
        let cell = self.doc.cell_of(actor.guid).folder();
        rows.push(OutlinerRow {
            key,
            depth,
            kind: RowKind::Actor(actor.guid),
            label: if actor.name.is_empty() {
                guid_text(actor.guid)
            } else {
                actor.name.clone()
            },
            type_name: actor.type_name(),
            open,
            count: visible,
            matched: self.shown.is_some() && self.filter.matches(actor, &cell),
            part: actor.member.is_some(),
        });
        if open == Some(true) {
            self.list(
                children,
                &format!("a:{}", guid_text(actor.guid)),
                depth + 1,
                rows,
            );
        }
    }
}

fn short(name: &str) -> String {
    let mut out: String = name.chars().take(12).collect();
    if name.chars().count() > 12 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{tags_value, Light, Transform, LIGHT, TAGS};

    #[test]
    fn the_filter_parser_reads_keys_quotes_and_words() {
        let f = OutlinerFilter::parse(r#"type:Light  tag:Night name:"Box A" lamp cell:0_0 odd:"#);
        assert_eq!(f.types, ["light"]);
        assert_eq!(f.tags, ["night"]);
        assert_eq!(f.names, ["box a"]);
        assert_eq!(f.cells, ["0_0"]);
        assert_eq!(f.text, ["lamp", "odd:"]);
        assert!(OutlinerFilter::parse("   ").is_empty());
        let lamp = Actor::new(1, "Desk lamp")
            .with(LIGHT, Light::default().to_value())
            .with(TAGS, tags_value(&["night"]));
        assert!(OutlinerFilter::parse("type:light tag:NIGHT desk").matches(&lamp, "0_0"));
        assert!(OutlinerFilter::parse("type:mesh type:Light").matches(&lamp, "0_0"));
        assert!(!OutlinerFilter::parse("type:light tag:day").matches(&lamp, "0_0"));
        assert!(!OutlinerFilter::parse("cell:1_1").matches(&lamp, "0_0"));
        assert!(OutlinerFilter::parse("name:\"desk l\"").matches(&lamp, "0_0"));
    }

    fn level(n: u64) -> WorldDocument {
        let mut doc = WorldDocument::new("/nowhere");
        let mut parent = Actor::new(1, "Street").with_transform(Transform::at([0.0; 3]));
        parent.folder = "Town/Streets".into();
        doc.insert(parent);
        for i in 0..n {
            let mut lamp = Actor::new(100 + i, format!("Lamp {i:04}"))
                .with(LIGHT, Light::default().to_value());
            lamp.parent = Some(1);
            doc.insert(lamp);
        }
        doc.insert(Actor::new(2, "Sun").with(LIGHT, Light::sun().to_value()));
        doc
    }

    #[test]
    fn rows_nest_folders_and_children_and_bucket_crowds() {
        let doc = level(5);
        let mut outliner = Outliner::new(100);
        outliner.update(&doc);
        let labels: Vec<_> = outliner
            .visible_rows(0..99)
            .iter()
            .map(|r| (r.depth, r.label.clone()))
            .collect();
        assert_eq!(labels[0], (0, "Town".into()));
        assert_eq!(labels[1], (1, "Streets".into()));
        assert_eq!(labels[2], (2, "Street".into()));
        assert_eq!(labels[3], (3, "Lamp 0000".into()));
        assert_eq!(labels.last().unwrap(), &(0, "Sun".into()));
        outliner.toggle("f:Town");
        outliner.update(&doc);
        assert_eq!(outliner.total_rows(), 2);

        let doc = level(2500);
        let mut outliner = Outliner::new(1000);
        outliner.update(&doc);
        // Town, Streets, Street, three closed buckets, Sun.
        assert_eq!(outliner.total_rows(), 7);
        assert_eq!(outliner.visible_rows(3..4)[0].count, 1000);
        let row = outliner.reveal(&doc, 100 + 2400).unwrap();
        assert_eq!(outliner.visible_rows(row..row + 1)[0].label, "Lamp 2400");
        assert_eq!(outliner.total_rows(), 7 + 500);

        outliner.set_filter(OutlinerFilter::parse("name:\"lamp 0007\""));
        outliner.update(&doc);
        let shown: Vec<_> = outliner
            .visible_rows(0..99)
            .iter()
            .map(|r| r.label.clone())
            .collect();
        assert_eq!(shown, ["Town", "Streets", "Street", "Lamp 0007"]);
        assert_eq!(outliner.matches(), 1);
    }
}
